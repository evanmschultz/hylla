# DEFERRED LEDGER — single source for everything postponed (est. 2026-07-12)

> HARD RULE: anything deferred/eval-gated/waiting lands HERE with (a) what, (b) WHY deferred,
> (c) what unblocks it. Reviewed at every wave close + milestone. Remove only when shipped or
> dev-killed. Plan docs stay forward-looking; this is the don't-forget file.
>
> **Optimization policy:** DL-110/DL-111 governs every speed and artifact-size row. Numeric
> values are measured goals/regression telemetry requiring review and honest rebaseline, not
> immutable MVP, merge, or capability vetoes.

## Product roadmap (deliberately post-MVP — dev-ruled 2026-07-12)

```toon
roadmap[30]{id,what,why_deferred,unblocked_by}:
  RM43,"RELEASE ARTICLES (dev-ruled 2026-09-26): several articles on Hylla, one on bage and one on lagom. The lagom article and some Hylla articles MUST say plainly that lagom SHOULD NOT NEED TO EXIST: it is a stopgap and a message to harness and MCP builders to make agents and tools limitable by design (docs/OPEN_LETTER_HARNESS_GAPS.md item 6). The remaining legitimate use is limiting third-party MCP servers that lack that flexibility, and that shrinks as MCP designs change (e.g. stateless servers). Paper posture: only what we measured.","written at release, not before","release, on the developer's word"
  RM44,"IS LAGOM STILL NEEDED? — a recurring research check (dev-ruled 2026-09-26). Periodically, and before every release, a read-only research pass checks whether Claude Code (and later other harnesses) and the MCP spec now allow per-agent tool and argument limits natively. If lagom is no longer needed for a case, raise it with the developer before changing anything.","lagom is by design temporary; its need must be re-proven, never assumed","before each release, and whenever a harness or MCP spec release notes mention tool permissions"
  RM45,"CONCEPT INDEX DATABASES ACROSS SHARDS (dev-ruled 2026-09-26): concept mapping that spans several databases, e.g. 'concept' dbs that act as indexes, holding edges between nodes in different dbs. Concept agents stay scoped to one artifact or db at MVP (DL-383 item 11).","depends on sharding (RM10) and on single-db concept mapping being proven first","RM10 sharding design + concept mapping proven"
  RM46,"UNKNOWN FORMATS — OPEN QUESTION, COMMUNITY INPUT WANTED (dev-ruled 2026-09-25, narrowed by DL-386). How should Hylla handle a format it has not built a parser for (Julia, an unusual doc format)? By default Hylla refuses the whole ingest and asks for an issue (SPEC INV-218). MVP adds ONE declared, opt-in, loudly warned way out for text files: the generic plain-text splitter (DL-386). Richer answers — per-format readers, user-declared parse rules, a better default splitter — come from real usage and the community (RM48, RM49).","the right answer should come from real usage and the community, backed by reproducible data","MVP shipped; community discussion first, then a DL ruling before any new route exists"
  RM48,"THE PLAIN-TEXT SPLITTER IS A FIRST DRAFT — REFINE IT ON PROVEN EVIDENCE (dev-ruled 2026-09-26, DL-386). MVP splits generic text by line breaks and the declared size, with ZERO overlap: nodes never share bytes (content stored once, DL-348 item 7), and measured studies found stored overlap gave no gain (Chroma chunking evaluation; arXiv 2601.14123). Much standard tooling DOES overlap, as a hedge against uncertain breaks; we chose not to, and this choice is expected to change as we learn. Options to evaluate: overlap only in the embedding input; neighbour context at retrieval time by graph edges; an optional overlapping mode; adopting a maintained splitter dependency. The graph already carries some neighbour context: a concept agent prompted with graph context sees the summaries of a node's immediate neighbours when it builds concept edges. Changes need reproducible real data, benchmarks, papers or proven projects (CONTRIBUTING.md).","first build the simple version and measure it; changing it on intuition would repeat the uncertainty overlap exists to hedge","retrieval benchmarks (DL-348 item 9) on real corpora, plus community evidence"
  RM49,"DECLARED EXTERNAL READERS FOR FORMATS HYLLA DOES NOT PARSE (dev-ruled 2026-09-26, DL-386; the name is open — NOT 'plugin', which Anthropic uses, and NOT 'mod'). A reader is a declared command, shaped like a language-server declaration: argv, the files it matches, a protocol version, total and no-progress timeouts, a maximum output size. It runs in its own temp dir with the file on stdin and prints JSON nodes carrying BYTE RANGES ONLY, never text, so it cannot invent content. Hylla checks the ranges before any write — in bounds, sorted, on UTF-8 boundaries, leaves not overlapping, every byte covered, every kind declared with a prompt body — and any failure refuses the whole ingest. Hylla's own plain-text splitter is the first reader, so the contract is proven on a real route. Ideas from Pandoc JSON filters, Tika /rmeta, the Docling schema version and LSP position encodings; the contract itself is ours.","MVP ships the built-in splitter only; the contract should be proven on it before outside readers exist","plain-text splitter shipped through the contract + a name the developer picks"
  RM50,"MAKE HYLLA ADAPTABLE WITHOUT A RECOMPILE, AS FAR AS SAFETY ALLOWS (dev-intent 2026-09-26). The developer's picture, as understood: much of Hylla should be something a user can plug in and use — the way some harnesses treat almost everything as an add-on — while the storage and ingest cores stay declared-but-fixed, because their data guarantees cannot be handed to arbitrary code. Candidates: declared readers (RM49); a TypeScript layer that can change the app's views, layout and feel; shipped definitions users replace (workflows, prompts, taxonomies already follow this). Open: the NAME (not 'plugin', not 'mod'), where the line sits between declared data and user code, and how user code is sandboxed. Talk it through with the developer before any design.","the idea is bigger than MVP and the line between safe declaration and user code needs a design","MVP shipped; a design conversation with the developer first"
  RM47,"PROJECT TEMPLATES — start a new project in any language with the user's chosen setup (dev-ruled 2026-09-25). Much broader than an agent config: agent settings and hooks, git setup, CI, lockfile and pinning habits, and whatever else the user wants a fresh project to start with. The user builds templates and can cherry-pick from existing projects. Global Claude settings stay essentially empty; each project carries its own. Look at the INTENT of the developer's earlier `ta` and `tillsyn` projects (copy settings to get projects started) and discuss it with him; take the intent, not their code.","not MVP; talking about it now derails MVP work","MVP shipped — scheduled soon after, starting with a discussion with the developer"
  RM26,"robots.txt policy for web ingest (dev-ruled 2026-08-31: NOT MVP, but MUST be decided post-MVP). MVP web ingest fetches a SINGLE user-supplied URL and does NOT request or honour robots.txt. The reasoning: a fetch of a URL the user typed is a user agent acting for the user, and robots.txt governs automated crawling — which DL-251 already forbids Hylla from doing. THE DEVELOPER'S OWN CAVEAT IS THE REASON THIS ROW EXISTS: someone can automate single-URL ingest in a loop, and at that point it IS a crawler in everything but name, so the MVP reasoning stops holding. THIS IS AN OPEN-SOURCE APP AND THE RULING IS EXPLICITLY NOT TO BUILD PREVENTION IN — the leaning is toward WARNINGS and README/docs guidance about responsible use rather than a hard block. Decide post-MVP: honour-and-refuse, honour-and-warn, or document-only; and whether rate limiting or a loop-detection warning belongs alongside it","MVP scope is one URL per invocation with no crawl; honouring robots.txt would add a pre-request fetch+parse on crates/hylla-web/src/client.rs — the file WI-W2/W3/W4 own and WI-S1 through WI-S3 consume — plus a new droplet, a new dependency survey and ordering edges across seven nodes, for a case MVP does not create","MVP web ingest shipped; revisit BEFORE any batch/automation surface lands, since that is the trigger that invalidates the MVP reasoning"
  RM9,"drill-down ingestion (code deps N layers; paper refs N layers)","needs dedicated design phase (layer semantics, budget, vuln-join surface) before any build; drill-down repos = UNTRUSTED, static-read ONLY (no code-executing git ops), behind the RM20 trust gate","MVP complete + design unit w/ dev review + RM20 trust gate"
  RM19,"code-execution SANDBOX + RED-TEAM capability (dev 2026-07-13, emphatic roadmap): eventually Hylla gains a sandboxed environment to RUN/red-team code — but this is EXPLICITLY roadmap. MVP ingest does run language servers, which execute code, under a TRUSTED-INPUT ASSUMPTION with a point-of-use warning (DL-250); this row is the sandbox that lets Hylla deliberately run or red-team code, trusted or not","MVP relies on the trusted-input assumption rather than containment; safe code-execution needs a real isolation/sandbox design + threat model","post-MVP dedicated security design track; pairs w/ RM18 adversarial sandbox"
  RM20,"trust-gate feature FULL policy (drill-down non-owned-repo rules, per-source trust levels). AMENDED 2026-07-13 (dev, twice): the trust POPUP itself is pulled INTO MVP — VS Code/Claude Code-style 'do you trust this repo?' prompt BEFORE Hylla does GDD on a repo; trusted dirs+repos persisted in settings.db; GDD/edit tools REFUSE on untrusted (editing untrusted code is NEVER allowed, period). PRECISION (DL-249/DL-250): the popup gates GDD/editing. INGESTION BUILDS NO TRUST MACHINERY AT MVP and ASSUMES its input is trusted; MVP ingestion RUNS CODE, because LSP-assisted edge resolution is MVP and language servers execute build scripts, proc-macros and plugins. The MVP control is a WARNING on every ingest tool def and CLI surface — DO NOT INGEST UNTRUSTED CODE — never a gate. PER-ARTIFACT TRUST STATE (each artifact carrying its own trusted flag) IS THIS ROADMAP ITEM, and together with RM19/RM23 sandbox isolation it is what REPLACES that assumption, making it safe to ingest code you do not own. On TRUSTED repos git status/LSP/format are wanted GDD-IDE features. What stays roadmap here = the full non-owned-repo drill-down policy + per-source trust taxonomy","MVP ships the popup + refuse-on-untrusted; the fuller policy machinery lands with drill-down","RM9 drill-down design (popup itself = MVP wave-2 unit)"
  RM21,"untrusted-repo SAFE reader: read repo contents at a ref WITHOUT executing any config helper/hook/filter (pure-Rust gix object/ref read, or config-stripped) — the mechanism the drill-down path uses on non-owned repos","needed only when drill-down (RM9) lands; MVP git ops touch only the user's own trusted repo","RM9 drill-down build"
  RM22,"native-parser sandboxing (pdfium C++ on untrusted PDF; any memory-unsafe parser on hostile bytes): a MEMORY-UNSAFE-PARSER class the RM20 trust gate does NOT solve (even a trusted file can be malformed). NO DOCKER (dev pref). AMENDED 2026-07-13 (research-verified; SPEC §12.24 carries full detail): original wasm-first premise FALSE — pdfium-render wasm = BROWSER-ONLY (wasm-bindgen JS shims, issue #159: wasm32-wasip1/wasmtime fails); no public WASI pdfium exists; RLBox precedent = 5 modest C libs not pdfium-scale C++. PRIMARY = subprocess + OS sandbox (Chrome pdfium model): slim hylla-pdf-worker bin; Linux Landlock(rust-landlock ABI v7)+seccomp, macOS Seatbelt sandbox_init, Windows AppContainer (needs windows-rs work). pdfium→WASI→wasmtime = contingent research track only. LAYERED HALF **SHIPPED 2026-08 — NOT deferred; THIS ROW NOW TRACKS THE SANDBOX WORKER ONLY**: the pure-Rust structural pre-parse gate (lopdf 0.44.0 MIT) runs on raw bytes before the document reaches pdfium at crates/hylla-doc/src/loader.rs:172 (the library itself is already bound by then via bind_at:148), implemented at crates/hylla-doc/src/gate.rs:206 `gate()`, with PdfGateError at :104 covering file-size/object-count/nesting/decompression-ratio+total/page-count and PdfGateWarning at :169 carrying the pdfid-style /JS /OpenAction /AA /Launch /EmbeddedFile flags as NON-fatal typed warnings. ⚠ KNOWN DEFECT IN THE SHIPPED HALF: hylla-config::resolve_pdf_gate_caps (pdf_gate.rs:111) has ZERO production callers — every caller sits under `#[cfg(test)] mod tests` (pdf_gate.rs:123) — and loader.rs:172 passes `PdfGateCaps::default()`, so a user's DECLARED caps are silently replaced by the compiled constants of `impl Default for PdfGateCaps` (gate.rs:87) — a HYLLA.md §1 hardcodes-nothing violation, owed as a code fix. AV pre-scan as primary = REJECTED (signature-blind to novel pdfium exploits, 5/64 VT zero-day datapoint; ClamAV = GPL + ~107MiB DBs + stale bindings — never bundle); optional later layer = yara-x (BSD-3, pure Rust) known-family-only, documented honestly. PROVE+TEST unchanged: (1) tracked hostile-PDF corpus (pdfium OSS-Fuzz crashes + pdf.js suite + CVE PoCs) → every one CONTAINED (typed error, host survives, no marker/syscall-escape); (2) cargo-fuzz/AFL to N-million iters, ZERO sandbox escapes, record corpus-hash+seeds+iters+runtime (reproducible, per no-grand-claims metrics rule). KEEP pdfium fidelity (org values PDF parsing) — pre-parse gate = validator, never the renderer","MVP accepts the pre-existing pdfium parse surface (bind_at loader.rs:148, Pdfium::bind_to_library :150 load TRUSTED bundled dylib) + HAS the cheap pre-parse gate; full worker sandbox = dedicated design","sandbox worker = post-MVP security track (pairs w/ RM19). Pre-parse gate half CLOSED — do NOT re-plan it; only its config-wiring defect remains"
  RM10,"db sharding / multi-db files — LOCAL AND ORG BOTH (dev-ruled 2026-09-12: sharding is a declared OPTION for LOCAL use, not only an org-scale concern; a personal corpus may outgrow one file and must shard without moving to a server)","ALL four index mechanisms single-file-assuming today (FTS5 bm25 non-comparable across files, per-file ANN, BFS stops at shard boundary, per-file snapshot monotonicity) — cross-cutting redesign not adapter tweak. THE MVP OBLIGATION IS FORWARD-COMPATIBILITY, NOT SHARDING: MVP ships single-file, but must not bake in assumptions that make the redesign a rewrite. Four named constraints, each falsifiable against MVP code — (a) the storage TRAIT must express traversal as a SET-BASED/k-hop operation, because `EdgeQuery.from` being a single `Option<NodeId>` makes a frontier expansion INEXPRESSIBLE and forces every caller to fetch-and-loop, a shape that survives any engine port; (b) no caller may assume ONE writer, ONE file or free transactions — `apply_cas`'s contract naming `BEGIN IMMEDIATE`, and the ConceptMutation predicate requiring zero live `expresses` edges across the ENTIRE database inside the write txn, are the two that force a distributed transaction; (c) the partition key must be the `(artifact_id, branch)` pair already carried by `ArtifactRef`, and nothing may depend on cross-artifact atomicity that key cannot give; (d) ranking must not assume globally comparable scores — FTS5 bm25 is not comparable across files, so a blend that silently compares them breaks at the first shard","post-MVP redesign unit; Q-future: cross-shard embedding+graph indexing. The forward-compat constraints (a)-(d) are MVP-BINDING and are the cheap half — none requires sharding to land, each is a defect if violated now"
  RM11,"NebulaGraph adapter","community v3.8.0 lacks native vector+FTS (v5 = Enterprise-only), server-only cluster breaks embedded/no-Docker tenet, nGQL has no transactions (apply() atomicity), Rust clients stale","nebula community reaching vector/FTS/txn parity OR product need; seam guard held NOW (no SQLite-FTS5/transaction assumptions in callers)"
  RM12,"concept-mapping + weight refinement loop","continual-improvement track, not a shippable unit","post-MVP cadence"
  RM13,"rmux/tmux over ssh (tailscale) — the MOBILE APP half is PROMOTED INTO MVP by DL-340 and no longer waits here","depends on stable desktop MVP + api surface","MVP shipped"
  RM14,"fuller version-ordering algorithm for CODE (dev 2026-07-13): detect the scheme the code ACTUALLY uses — semver when present, but NEVER force semver onto non-semver code (calver, editions, plain tags); ordering algos per scheme — community input explicitly invited (this is where the community RFC lands)","MVP bit-pack suffices for semver release ordering; per-scheme detection + full precedence (prerelease chains, build metadata) needs its own design track","V-units shipped + community RFC"
  RM15,"back-in-time/go-back ingest of older versions writ large (relaxes SPEC §3.7 forward-only; SPEC §12.20 = the SPEC-side carrier)","forward-only + as_of time-travel reads cover MVP; retro-ingest needs snapshot-allocation + window-rewrite design","dedicated design unit post-MVP"
  RM16,"external-commit detection/reconcile (commits made outside hylla_gdd_commit) + optional 'hylla gdd install-hooks' pre-commit guard (defense-in-depth, SPEC §12.21). NOT DEFERRED HERE: the reconciliation tool that checks version, git-hash and snapshot windows against bytes and git history on every re-ingest of an existing artifact, on PR review and on demand is MVP (DL-496 item 3)","MVP REQUIRES only the ingest reconcile path to refuse on working rows — fail-loud report, no auto-clean (DL-234, SPEC INV-077; the shipped pipeline still deletes them, which is owed as a code fix); proactive detection = roadmap","post-MVP; watcher overlaps SPEC §12.15"
  RM18,"LLM-adversarial static-analysis sandbox (dev 2026-07-13): sandboxed env where LLMs attempt to BREAK a codebase using ONLY the static graph knowledge (tier-1+tier-2 nodes, system-created edges) — surfacing resource/memory/concurrency issues devs can fix BEFORE they ship, so devs reduce their OWN attack surface. NOT us building detectors slowly ourselves — COMMUNITY-driven (GDD begs for a dedicated competent community); we take community input on it. Also community weighs in on WHICH granularity is most cost-effective for a static system (NOT carte blanche over hylla internals — hylla stays hyper-adaptable/customizable, community advises the granularity catalog)","needs the granular tier-2 static substrate live + a dedicated community; goal = prevention-by-construction, not post-hoc vuln scanning","static-substrate (tier-2 nodes) shipped + community RFC"
  RM17,"agent version-detection at ingest (dev 2026-07-13, FIRST post-MVP item): NON-code artifacts — the ingesting agent FINDS/DETERMINES the release version (edition, DOI-revision, publication date) from the artifact itself, and if it CANNOT determine it, it ASKS the user — never guesses, never defaults; CODE — detect semver or the repo's native scheme, DO NOT force semver where absent (feeds RM14 per-scheme ordering)","MVP release identity = optional user-supplied --release-version/--release-label (non-git) or auto git-ordinal (code); detection agents need the enrichment/harness stack live","MVP shipped — scheduled first post-MVP, EXCEPT reading a code artifact's semver from its manifest per commit, so 'at version X' resolves to the earliest git commit carrying X: that is MVP (DL-496 item 2; GDD copy plan lane L25 `earliest-release`)"
  RM27,"UNCHANGED RE-INGEST DETECT-AND-REFUSE (DL-256). If an artifact is byte-identical to what is already stored under the SAME (artifact_id, branch) PAIR, REFUSE with a typed error naming it and that its content is already present. THE KEY IS THE PAIR, NEVER artifact_id ALONE: a freshly forked branch has an identical tree, and keying on artifact_id alone makes every undiverged branch permanently uningestable while HYLLA forbids artifact-copy-per-branch. Today nothing compares incoming content against stored content, so an unchanged re-ingest is accepted. TWO CARVE-OUTS, both load-bearing. (1) THE RELEASE STAMP IS NOT A GRAPH WRITE: an unchanged-tree ingest carrying a NEW commit identity, or an explicit --release-version, STILL records its git ordinal and snapshot_versions row - `git commit --allow-empty` plus a tag is standard release practice, and refusing it outright makes the new hash permanently unresolvable and leaves a hole in the ordinal sequence. Refuse the CONTENT re-ingest, never the release identity. (2) CRASH RECOVERY: SPEC INV-078 keeps finished work and a rerun picks up only what failed (DL-481 item 4, DL-486 item 2); a rerun carries byte-identical input under the same pair, so the comparison MUST NOT refuse a rerun of an unfinished ingest or it blocks the path it was never meant to touch. THE COMPARISON BASIS remains the open design question: per-file content hash, tree hash, or git commit identity - note two DIFFERENT commits can carry IDENTICAL trees, so commit identity and tree identity give different answers and the choice must be stated.","MVP DOES NOT CARE ABOUT THIS AT ALL and is happy path by ruling: no MVP unit may be blocked, delayed or re-scoped on account of it, and it is explicitly not protection against operator misuse, which MVP does not attempt anywhere. The gap is the missing refusal only, never lost work: re-ingest is always incremental, only what changed is re-done and history is never thrown away (DL-485 item 5), so an unchanged re-ingest that destroys summaries or re-bills spend is a defect against DL-485, not part of this item.","post-MVP; ideally with community help. An agent proposing to fix this before MVP feature-complete should be pointed at DL-256."
  RM28,"GRADE VERACITY BEYOND THE FIXED MAP, AND MAKE ITS CONSTANTS DECLARABLE (DL-257). WHAT ALREADY SHIPS, so nobody 'simplifies' it away: crates/hylla-ingest/src/retraction/apply.rs veracity_for maps FOUR retraction kinds to THREE values - Retracted 0.0, Concern 0.5, Corrected 0.5, Reinstated None - production-wired through `hylla ingest retractions`, range-validated fail-loud on nodes and edges. Reinstated deliberately returns None (restores no-external-fact-asserted) rather than a fabricated 1.0, and Corrected reuses the concern midpoint rather than inventing a fourth constant. THE SIGNAL IS ALREADY GRADED; IT IS NOT A BOOLEAN. Deferred is the algorithm that grades beyond a fixed lookup: how strongly a refutation reduces credibility, whether and how the reduction attenuates along the dependency closure, and how independent signals combine. ALSO OWED HERE AND LIVE TODAY: those three constants are COMPILED with no declaration path, so a user cannot override what Concern is worth - a HARDCODES-NOTHING violation on a shipped route.","the fixed map is honest for ONE signal source and four declared kinds; grading beyond it needs either more sources or real data on how flags spread, and a confidence number nobody can falsify is worse than no number. Making the constants declarable is cheap but pointless before the algorithm that consumes them is decided.","transitive propagation shipped and dogfooded, giving real data on how flags actually spread; pairs with RM29, since WHO may refute determines what a grade can mean"
  RM29,"COMMUNITY-LEGITIMACY MECHANISM FOR REFUTATION - OUTSIDE CONTRIBUTION EXPLICITLY WANTED (DL-257). A refutation must reflect the judgement of the scientific community writ large, not one user clicking once. Decide who may assert a refutation, what evidence an assertion carries, how competing assertions resolve, and how a local graph reconciles an external consensus signal. This is an open invitation for community input, not a question Hylla settles alone.","MVP has NO such mechanism and must never imply one. The MVP signal is the FIXED GRADED MAP in RM28 (veracity_for), sourced from named DOI-keyed retraction sources. Corpus-scale veracity determination over the scientific literature, and fast lookup at that scale, are not within MVP reach, and a single overstated sentence about detecting refuted science is worse than shipping nothing here because it invites trust the mechanism cannot carry.","post-MVP community RFC alongside RM14 and RM18; needs the fixed map plus propagation live first, so there is something real to attach legitimacy to"
  RM30,"FORMAT CONVERSION BEYOND MARKDOWN (DL-258): graph to document, and conversion between richer document types - docx, epub, PDF. MVP GDD scope is code AND Markdown, a directory of many Markdown files being a first-class case; beyond those two Hylla builds only what bage actually parses and ships it WITHOUT a correctness promise, finding the limits by execution and STATING them. Markdown is the one rich-ish target MVP owes.","at MVP the graph reaches text and simple formats and stops there. A conversion promise for a format bage cannot faithfully parse is a promise Hylla cannot keep, and a limit found by testing and left out of the docs is a documentation defect.","MVP GDD proven on code and on a directory of Markdown; then per-format, each landing with its stated limits"
  RM31,"FLAG AN ARTIFACT THAT DEPENDS ON AN OUTDATED DEPENDENCY WITH KNOWN VULNERABILITIES (DL-257). Reuses the refutation substrate: the vulnerable thing is marked and the mark bubbles TRANSITIVELY along actual dependency edges to every dependant, exactly as a refuted paper marks what cites it - a function carrying a vulnerability compromises every block relying on it, directly or through an intermediary. Bounded the same way: a codebase that has not adopted the affected version is not marked, at any distance. The review flag is the same one, and per DL-257 it is visible on every surface and permanent at MVP - which is precisely the behaviour this consumer wants, since the record that an old version or git hash carried a vulnerability is the thing worth keeping.","rides on the SPEC INV-217 marking substrate; conformance state for that substrate lives in docs/HANDOFF.md and is deliberately not restated here. Building this consumer before the mechanism it rides on would fix the design to one application. Vulnerability data is itself a cross-surface JOIN of SARIF findings rather than re-detection, so this composes two existing surfaces and adds no detector.","SPEC INV-217 transitive marking shipped, plus the SARIF findings join reachable per artifact"
  RM32,"GIVE Extract, Refine AND CrossJudge REAL PRODUCTION CONSUMERS (DL-260). All three are PRESENT IN THE PROMPT REGISTRY and referenced only by the registry and its own tests; no production path looks any of them up. MVP classifies them DeferredRoadmap and prompt resolution REFUSES a deferred key with a typed error naming the kind and this row - it does NOT silently fall back to a builtin, because a prompt that resolves to something nobody declared is the HARDCODES-NOTHING failure the fence exists to prevent. Registry presence is NOT acceptance; the roadmap work is the CONSUMER, not the template. Post-MVP each kind is unblocked independently - they are three separate pieces of work sharing one row only because they share one cause.","MVP is happy-path by standing ruling and does not build a consumer merely because a template exists. The alternative - wiring a consumer now to make a registry-coverage check pass - would ship an unexercised production path to satisfy a test, which is the tail wagging the dog. Deferring is only honest because resolution FAILS LOUD on a deferred key rather than degrading quietly.","per kind, when a real consumer is actually wanted. Nothing in MVP is blocked on this and no MVP unit may be re-scoped on account of it; an agent proposing to build these before MVP feature-complete should be pointed at DL-260."
  RM33,"What is deferred is ONLY the startup-reconcile CONVENIENCE - running the pending-declaration reconcile at process start on each surface rather than at next ingest. THE CORRECTNESS FIX IS NOT DEFERRED AND MUST NOT BE READ OUT OF THIS ROW: the finalize-then-die window is an OPEN DEFECT owed recovery or compensation under SPEC INV-078.","INV-078 IS NOT SATISFIED by the pending half being unaddressable — the failure runs the other way. Corpus finalization publishes the new head ATOMICALLY, so a process dying after finalization and before settings promotion leaves the COMMITTED binding readable and STALE over a corpus that has already moved - addressable inconsistent state, and every later enrichment then reads a profile never bound to the corpus it is enriching. Narrowing INV-078 in a NODE COMMENT has no authority under DL-262, whoever writes it. Only the TIMING of an already-correct reconcile is a legitimate deferral.","the recovery or compensation path shipped and graded first; the startup TIMING optimisation after. Do NOT cite this row as authority for deferring the correctness fix."
```

## Eval-gated (built behind flag; promotion blocked on evidence)

```toon
eval_gated[3]{id,what,why_gated,promotion_gate}:
  EG1,"TrustRank veracity propagation (weights layer 2)","propagation quality uncalibrated; wrong weights bias traversal corpus-wide","blind eval + per-model threshold calibration (SPEC §1.1.25); propagation edge-family decision (see OQ2)"
  EG2,"bage unit-level fusion promotion to default","genuine novelty, zero prior art; unit-alignment precision on prose unproven","blind eval beats naive judge-compose baseline at precision@budget"
  EG3,"MCP sampling fast path for enrichment","unavailable in Claude Code (confirmed live); agent-driven = default write path (SPEC §1.1.24)","host support materializing; default stays agent-driven"
```

## Ruled deferrals (dev rulings, standing)

```toon
ruled[3]{id,what,why,revisit}:
  RD1,"SPEC §7.2 worker pool (R9)","dev ruling 2026-07-12: defer; per-node ready-NOW feed suffices","if enrichment throughput proves insufficient at real corpus scale"
  RD2,"deno_core (TS-first) + wasmtime (guest-lang-agnostic) workflow runtimes","rquickjs ratified: small binary + no-JIT attack surface; fallbacks documented not built","TS-first authoring or multi-language guests becoming firm requirements"
  RD3,"terax upstream tracking","hard fork ratified; churn 122-293 commits/mo + bus-factor 1 makes chasing losing game","selective cherry-picks only, when a specific upstream fix is worth it (upstream = local remote)"
```

## Open questions blocking specific units (answer before/during owning lane)

```toon
open_q[8]{id,q,owning_lane,needed_for}:
  OQ1,"RESOLVED (DL-10 2026-07-13): NO license file in repo (GitLab API verified), CC0 unconfirmed → do NOT bundle; fetch-at-use ingester + citation","weights","closed — design constraint recorded in docs/archive/WAVE2_PLAN.md"
  OQ2,"veracity propagation edge family: containment vs analogy (retracted paper → concepts grounded in it)","weights","EG1 design; SPEC silent today"
  OQ3,"CLOSED: the retraction value map is the fixed map in crates/hylla-ingest/src/retraction/apply.rs veracity_for (DL-257; values in RM28). Conflicting notices resolve deterministically (select_winner: latest date, then source priority). Declarable constants and grading beyond the fixed map = RM28","weights","closed"
  OQ4,"RESOLVED (DL-10): non-versioned external_ids(scheme,value,node_id) registry + dormant retraction_sources side-table, two-sided lazy join; veracity on paper-root only at MVP","weights+ingest","closed — design in docs/archive/WAVE2_PLAN.md"
  OQ5,"RESOLVED (DL-10): 3 categories / 14 modes verified from arXiv 2503.13657v3 HTML; exact strings in docs/archive/WAVE2_PLAN.md = W8 classifier enum","workflow-engine","closed"
  OQ6,"RESOLVED (DL-10): tillsyn RESTART docs mined — MCP naming/event taxonomy/step_key/cache-key/kanban-fold carried into docs/archive/WAVE2_PLAN.md; daemon/PTY/mobile/Store dropped","workflow-engine","closed"
  OQ7,"audit.db retention default window (§14.5 audit.retention config key)","workflow-engine","RESOLVED (dev 2026-07-13): default = 30d, settable, 'forever' allowed"
  OQ8,"RESOLVED (DL-10): §1.1.30 binds the SPAWNER — consumer-driven path spawns nothing (no rundir); ANY Hylla-initiated spawn routes through hylla-harness RunDir + lagom pinning; no third path, enrich/concept never spawn directly","workflow-engine+enrich+concept","closed — W5 AC5 + W9 lock it"
```

## Upstream bugs we route around (watch for fixes)

```toon
upstream[5]{id,what,workaround,fix_signal}:
  UB1,"AFTER MVP (DL-417): codex --json/--output-schema broken with MCP servers active (openai/codex#15451)","parse non-schema output OR disable MCP for JSON runs","issue closed upstream"
  UB2,"claude CLAUDE_CONFIG_DIR undocumented + local .claude leak (anthropics/claude-code#3833)","dual route: standalone Claude/product isolation retains --bare -p --settings --mcp-config; DL-128 Codex-orchestrated MVP development (STALE route: MVP is Claude Code only, DL-417) deliberately omits --bare to load repo context but requires exact --tools/--allowedTools, CLI deny-first --disallowedTools, dontAsk, strict MCP, no Agent, exact add-dir, and durable verbose stream-json audit","documented config-root override that can retain explicit project instructions without local/user leakage"
  UB3,"AFTER MVP (DL-417): omp auto-inherits ~/.claude+~/.codex MCP config on first run","harness wrapper seeds clean profile BEFORE first run; isolation e2e regression test","upstream opt-out flag"
  UB4,"claude CLI + OpenRouter base_url: unsupported/unknown","claude default profile = subscription/Anthropic only; OpenRouter via omp/codex profiles is AFTER MVP (DL-417)","upstream support"
  UB5,"quickjs-ng 0.15.1 SIGSEGV during GC-under-OOM in memory_bytes band ~[1,970,000,2,040,000] bytes → host crash (rquickjs in-process) — DL-34/DL-113","QJS1 pushed/CI-green at 73d5b1b through checkpoint 0c25dc1/run 30148178750: reject inclusive 1,970,000..=2,040,000 before runtime/allocation; default 8 MiB remains outside it; full upstream closure stays deferred","audited quickjs-ng GC/OOM fix release"
```

## Ruled deferrals — additional (DL-25)

```toon
ruled_extra[1]{id,what,why,revisit}:
  RD4,"MCP/fe-api auto-git ingest parity: tools/ingest.rs + fe-api IngestRequest take a MANDATORY semver version and have NO git-provenance path (only CLI calls head_provenance) — optional version + head_provenance + GitOrdinal auto-recording would be an MCP contract change","no caller can express an auto-git MCP/fe-api ingest today; VD1 stamps their rows SemverBitpack (DL-25 Q1)","hylla_gdd_commit / tool-surface lane, or first consumer needing it"
```

(BC1 band-consistency sweep SHIPPED 2026-07-13 `ac577bb` — 5 live prod sites converted incl. 2 tuple-ctor mints the grep missed; methodology note in MVP_DECISIONS_LOG DL-25 addendum.)

## FE-surfaced backend gaps (DL-30/DL-32, non-blocking; devserver is dev-only)

```toon
fe_backend[4]{id,what,why_deferred,unblocked_by}:
  FB1,"search language facet: adapter 500s on language filter (no language column on nodes); every SearchHit.language=null. FE2 dropped the facet, kept SearchQuery.language seam as forward wire-mirror","search works on kind facet + full-text; language filtering is additive, not MVP-blocking","add language column to node search projection (hylla-search/storage), then re-enable FE2 facet"
  FB2,"trust_list envelope parity: devserver /trust_list returns bare TrustRow[]+Unix-i64 vs Tauri hylla_trust_list {items,truncated}+RFC3339; FE client normalizes both at seam (no silent cap)","both legs work; FE handles the asymmetry correctly; long-term the two Rust legs should align","align devserver + Tauri trust_list wire shape (small rust unit)"
  FB3,"no /trust_delete route on devserver; e2e revoke = overwrite-to-denied","inert for tests (unique disposable paths); real revoke exists via trust_set denied","add /trust_delete devserver route + Tauri cmd"
  FB4,"no de-ingest route: e2e growth tests accumulate nodes in the shared corpus; can't un-pollute","tests use isolated artifact ids (graph-e2e-growth); acceptable for dev devserver","add a devserver de-ingest/reset route for e2e hygiene"
```

## Trust-substrate residuals (DL-14, accepted for MVP)

```toon
trust_resid[3]{id,what,why_accepted,revisit}:
  TR1,"trust-path matching applies NFC + Unicode FULL case-fold (focaccia 2.0.0 CaseFold::Full — no simple-fold API; Full folds ß→ss = OVER-deny on denied side = false-deny-safe) on denied prefixes; trusted prefixes = byte-exact post-NFC; İ↔i NOT folded (İ→i+combining-dot ≠ ascii i)","exotic folds name DIFFERENT dirs on APFS/NTFS so no same-dir false-trust hole; full ICU locale fold = YAGNI for MVP; trust gates the user's OWN repos + T2 fs::canonicalize is the enforcement-point defense","a filesystem that folds them to one dir enters scope, OR full-fold demanded"
  TR3,"NTFS/ext4 are normalization-PRESERVING: a canonically-equivalent NFD-named sibling dir (byte-different on disk) matches an NFC-stored trusted prefix post-NFC → trust extends to a DIFFERENT directory there","different-dir divergence, outside the same-dir authority-hole bar; edge case (user-created NFD sibling of a trusted dir); T2 fs::canonicalize normalizes real paths at enforcement","if different-dir trust-extension proves exploitable in practice; add per-FS normalization awareness"
  TR2,"settings-layer trust match is lexical (no symlink resolution) — pre-clone path recording needs it","enforcement point (T2 MCP gate) fs::canonicalize()s the real existing repo root before trust_check, closing the symlink escape where it matters","T2 must carry the canonicalize step (DL-12); if a caller gates without it, re-open"
```

## CI (DL-31)

Coverage is NIGHTLY-BLOCKING (`.github/workflows/coverage.yml`), off the push path; the coverage
floor's local behaviour is stated in HYLLA.md §2.

```toon
ci_watch[1]{id,what,why,unblocked_by}:
  CI2,"TROUBLESHOOTING POINTER for a hung CI test job: spawn teardown signals the process group through a direct libc::killpg syscall, never a `kill` subprocess (Linux util-linux kill misparses a negative pgid). If a NEW hang appears, reproduce it in a Docker rust:1-bookworm linux/amd64 container; the nextest hang guard (.config/nextest.toml 45s×2) names the test","orphaned descendants holding nextest's output pipe open hang the whole Run step past the per-test timeout","closed; reopen on a new hang"
```

## Environment / housekeeping (small, forgettable — hence here)

```toon
env[8]{id,what,why_open,action}:
  HK1,"push policy","RESOLVED (DL-24): standing consent — push main after each green group; main synced 2026-07-13","close at next ledger prune"
  HK2,"nightly routine via /schedule (Fable rollout item 6)","never set up","dev opts in"
  HK3,"/code-review ultra milestone size-gate thresholds (rollout item 7)","unconfirmed","confirm at first milestone review"
  HK4,"memory-file prune of superseded Go-era handoffs (rollout item 8)","dev-run rm required","dev runs rm"
  HK5,"RESOLVED 2026-07-18: typescript-language-server installed globally by dev","closed","prune row at next ledger sweep"
  HK6,"graph has 2 self-loop edges (doc concept extraction; was 3, incremental 2026-07-13 update)","cosmetic health-check flag","next full graph rebuild — verify gone, then close row"
  HK7,"workspace load-flake class (BROADENED 2026-07-19): hylla-harness timeout_kills_process_and_all_descendants + concurrency_is_bounded_by_the_semaphore, hylla-cli lagom_compat hylla_serve_tolerates_lagoms_double_initialize_probe (10s serve-spawn), PLUS hylla-ingest xfile_ingest real-bage tests (aliased_reexported_member_path_never_binds_unrelated_top_level_fn, attribute_item_never_binds_a_same_named_import) + hylla-concept handlers_sqlite link_corpus/submit tests — ALL hit the 45s×2=90s terminate-after under full-workspace parallel load (esp. when a graphify rebuild runs concurrently), PASS isolated (the two xfile tests = 8.2s/0.03s alone; QA-observed 2026-07-17 ×2 + 2026-07-19 ×3). ROOT CAUSE = CPU oversubscription, NOT hangs/slow tests. HARD LESSON: never run concurrent cargo nextest invocations, and expect timeouts if the post-commit graphify rebuild overlaps the gate.","timing-sensitive under CPU contention; nextest hang guard (45s×2) already in place","if recurrence: raise slow-timeout period (45s->90s) for the real-SQLite/bage crates, or nextest test-groups w/ bounded concurrency for hylla-ingest/hylla-concept; run the pre-push gate on a quiet machine w/ no graphify rebuild in flight"
  HK8,"recurring hazard (DL-100): stale target/debug/deps state (nlink 65535) strands hylla test-list children at macOS _dyld_start; signature and remedy live in HYLLA.md §11","not a code-test failure; the old workspace cache remains undeleted","run gates against the standing gate dir; delete/rotate the old cache only with explicit approval"
```

## Wave-0-scheduled (NOT deferred — listed so nothing slips between docs)

RUSTSEC/GHSA sweep on rquickjs before DEPENDENCIES pin · R2–R5 settle from existing plan recs ·
E-fixes (fe-api prod storage-adapter dep → devserver bin; bin [features] carving; EMBEDDING_DIM=8 →
configurable) · petgraph dead-dep check in hylla-search · hylla-mcp gdd.rs:253 temp_dir
prod-vs-test check · SPEC amendments batch. Lane-complete per HYLLA.md §10 (R3/R4/R5,
EMBEDDING_DIM) — prune this block at 4-lane merge (main code still hardcoded until then).

## Audit follow-ups (from 2026-07-12 quality audit; too deep for Wave 0/1 — do not lose)

```toon
audit_fu_extra[3]{id,what,why_deferred,unblocked_by}:
  AF7,"eviction/versioning hardening cluster (falsifier-surfaced 2026-07-17, several RUNTIME-PROVEN, all pre-existing semantics with no live caller hitting them): (a) heterogeneous-version batch + evict closes at MAX batch version → overlapping windows; (b) eviction close has NO forward-only guard — backward batch_version manufactures corrupt [5,2) windows (probe6 executed); (c) Structural CAS accepts working-band EDGES that promote/reconcile never clean (contradicts traits.rs 'edges have no working residue'; GDD batches carry edges: Vec::new() today); (d) test-double drops cs.evict_file_paths (no eviction staging, no EvictionRequiresVersion analog); (e) changeset.rs evict doc states nodes-only (impl decision open); (f) Structural CAS blind to same-version locator drift (region_hash unchanged, file_hash/offset changed — content_fingerprint wired to VeracityWrite only per DL-46.2); (g) Structural CAS writes ungated sibling nodes (reingest intersection changesets gate parent only — concurrent committed sibling apply overwritten w/ stale structural fields; veracity/enrichment grafted, structural not); (h) VeracityWrite working-band TOCTOU: wire phase-1 is_working() check vs CAS window — GDD advance_working between them lets the CAS close a LIVE working row into committed band (adapter reject_working_band scans batch rows only, anchor verify accepts working open-row start by equality; needs in-txn open-row is_working reject in adapter); (i) persist_band_advance = read-check-then-write on artifact meta — concurrent structural ingest can regress latest_version (lost update; needs atomic meta advance op)","no live caller mixes versions+evictions or writes working-band edges today; (f)/(g) = ratified single-anchor Structural shape + Phase-A interim leg; mid-Group-B out of unit scope per DL-47 convergence rule","versioning-hardening unit (G6/G9 adjacency, pairs w/ WG1): forward-guard + per-row close on evict, reject working-band edges under Structural (cheapest, matches contract), stage evictions in double + port-lock round-trip, content_fingerprint as secondary Structural anchor or documented window, per-batch-node Structural anchors or trait-doc'd sibling window"
  AF5,"prod std::env::set_var plumbing (hylla-cli ingest.rs:216,230 + hylla-mcp tools/ingest.rs set HYLLA_DOC__PDFIUM_LIB_PATH for hylla-doc loader)","env-as-IPC violates sole-env-reader SPIRIT (guard covers reads only); pre-existing, works; proper fix = explicit pdfium path param through config/loader API","small refactor unit any wave; touches hylla-doc loader signature"
  AF6,"builders repeatedly leave rustfmt-dirty code (2 lane gates failed fmt-only)","process nit; fix = fmt-before-done clause now standard in spawn prompts","monitor; if recurs after clause, add PostToolUse fmt hook"
```

```toon
audit_fu[12]{id,what,why_deferred,unblocked_by}:
  AF8,"NodeCore id↔scope coherence unvalidated: a node with core.scope=Artifact(X) but NodeId prefixed for Y is constructible via public apply(); scope-trusting consumers (retraction binding filter) inherit the hole (falsifier-routed 2026-07-17)","requires an already-buggy writer to exploit (CLI --doi binds the actually-ingested root); model-level validation gap predates the wire unit","model/apply validation unit: NodeCore::validate (or apply-time) enforces id-prefix ↔ scope artifact coherence"
  AF9,"S3a tier-2 checks = containment-presence pairing only; SPEC §6.12 per-function CFG dominance/all-paths analysis deferred per DL-45 ruling (presence pairing catches open-without-close in scope, NOT open-on-some-paths)","MVP slice ruled sufficient; CFG needs bage-side control-flow surface (tier-2 EarlyReturn nodes are the seed)","post-MVP CFG upgrade unit; community granularity input per RM18"
  AF10,"VOID — the static cross-file resolver these refine is DELETED (DL-348 item 1), so no unit is owed against them; kept for the bage-side asks alone. XH2 conservative known-gap set (DL-54; NONE constructs a false decl bind — all miss/coarse-direction): self::/super:: ImportTarget id collision (dir-namespace only on leading '.'); TS same-name value/type first-wins; walker symlink-skip unsurfaced; tsconfig extends-chain + nested-config CONSULTATION (counted+reported today, not consulted; per-nearest-config Project scoping = the real fix); unresolved re-export hop stops at file edge; py/ts/go golden positive rows SKIP-reported pending module normalization","XH2 shipped at the fixed point (deny-default candidacy, conservative spans, guarded hops) — refinements are additive precision, not correctness","import-form-aware refinement units, any wave; per-nearest-config scoping = small design unit"
  AF11,"VOID as a hylla gap — the XH2 golden and the Extracted edge it describes are DELETED (DL-348 item 1); the bage-side fact field is the only live half. bage ImportFact.conditional flag: cfg/attribute-gated imports (Rust #[cfg], TS/py conditional blocks) currently indistinguishable → XH2 golden conditional_import row = explicit SKIP-reported gap, edges emitted Extracted for cfg-gated uses","needs a bage-side fact field + per-grammar attribute detection → new bage tag + PR cycle","small bage unit (facts.rs rust_imports ancestor-attribute scan) + hylla routes conditional=true → Ambiguous arm; next bage release train"
  AF12,"hylla-ingest single-parse widening: extract_linkage re-reads+re-parses each code file (facts can't ride the runner's Send-safe output); interim = content-hash cross-check (typed ContentChanged) closing the TOCTOU divergence","runner output widening = small refactor touching runner/pipeline seam, deferred from XH2 scope","small refactor unit; removes double-parse cost on every ingest"
  AF13,"check-pack snapshot-pin threading: S3a GraphCheck loaders still build snapshot:None queries of their own; a lagom-pinned hylla_skill_run answers at its pin only because hylla-mcp wraps the store in a pinned read view (§14.1), so pin-correctness rests on that wrapper covering every content read rather than on the check's own query — hand a check an unwrapped store and it answers at HEAD, with no type saying otherwise","the wrapper is sound for the shipped registry: every content read either answers at the pin or fails loud with StorageError::ReadOnlyView, every write door refuses, and the refusal reaches an MCP client as invalid_params tagged read-only-view plus the refused method. The residual is the non-content doors that still answer at HEAD because they carry no node/edge row to pin: dep_drift (no snapshot argument, empty on the shipped adapter), get_artifact's latest_version, list_artifacts' per-artifact latest_version, snapshot_versions, ingest_checkpoint and artifact_mutation_epoch — a check reading those learns HEAD bookkeeping inside a pinned run, where filtering would instead fabricate. The eleven inherited side-store and working-band methods fail loud with their own ExternalFactsUnsupported / ActivationUnsupported / WorkingAdvanceUnsupported variants. Making the checks themselves snapshot-aware is a wider S3a query-surface refactor","checks-snapshot-awareness unit: SnapshotPredicate threaded through CheckRegistry::run_check into the tier2 loaders, retiring the wrapper — pairs w/ Track S follow-ups or G6/G9 versioning adjacency"
  AF14,"skill check-pack resource bounds + CLI surface (S3b routed MINORs): each check materializes full Vec<Finding> + reloads the artifact graph per check (3x/run) — token cap only, no memory/latency bound; hylla-cli run_skill has NO check registry → valid tier2 names error misleadingly (NoChecks surface)","cap-aware/streaming run_check + shared PairingGraph = perf unit; CLI registry wiring = small unit","follow-up units any wave; CLI minimum = distinct typed checks-unsupported-on-this-surface error"
  AF15,"VOID — `resolve_decl_target` and every hylla-side arm below are DELETED (DL-348 item 1); a cross-file code edge now comes from the language server, so none of this can fabricate one and no hylla unit is owed. The bage-side scope-binding asks survive on their own. XH3 §8d.1 source-occurrence residuals + TARGET chokepoint + over-suppression misses + coarse-FROM (DL-57 gate-4, bage v0.8.3, all probe-verified via real IngestPipeline+libsql). TWO ORTHOGONAL never-guess axes: (A) SOURCE-occurrence legitimacy — is an ImportedName occurrence a genuine cross-file use or a §8d.1 bage mis-tag of a local name; (B) TARGET-decl uniqueness — does a genuine import bind exactly ONE origin decl. AXIS A §8d.1 KNOWN-GAP FABRICATIONS — SCOPE OF CLAIM = the PROBED classes on v0.8.3, NOT exhaustive proof (a mis-tag outside the probed corpora is possible, follows bage's tag, orthogonal to axis B): PROBED-LIVE (all TypeScript, each 1 fabricated Extracted edge) — nested TS enum (in a fn/method body); TS `namespace`/`internal_module` (SpanOnly — never in the top-level decl index, so the same-file-decl guard STRUCTURALLY cannot fire); TS 5.2 `using` decl colliding with an imported name. PROBED-CLOSED upstream in v0.8.3 (definition-name identifiers dropped): Rust assoc-item decl-name (locked FIXED by assoc_item_decl_name_emits_no_reference) AND Python PEP-695 type params (`class C[T]`/`def f[T]` both 0 edges; Python has no probed residual). Go probed non-fabricating (generic params in TYPE position; dot-import stays Undecidable glob-member, never ImportedName). Axis-A GUARD = defense-in-depth for the top-level-collision subset only (VERIFIED FIRING: top-level TS enum vs import{E}). AXIS B TARGET CHOKEPOINT (gate-4 TERMINAL UNIFICATION): resolve_decl_target gathers ALL candidates (own top-level decl, every re-export hop incl aliased BOTH directions — `pub use self::X as Y` + sourceless `export {make as build}` ExportKind::Other — and facade own-decl-vs-re-export splits) in ONE walk and mints a decl edge ONLY on proven uniqueness (Unique return); the earlier per-LAYER checks (same-file ambiguous_decls, cross-file export-index split, facade hybrid, alias arms) each leaked a wrong-TARGET class because they sat on different sides of the seam. SCOPED claim (NOT universal): the candidate universe = the top-level decl index PLUS bage-EMITTED re-export/glob rows (§8c); anything the chokepoint cannot prove unique OVER THAT UNIVERSE is conservative/file-edge. bage v0.8.4 (BF4) EMITS the shapes v0.8.3 dropped — restricted-vis `pub(crate) use` (P5), brace-group flatten (S2), bare-module/`{self}`/`pub extern crate` all flow through reexport_branches; glob rows (name='*') gathered as anonymous uniqueness-poison (S3 Rust cross-namespace, S4 TS `export * as ns`). Locked Rust+TS by facade_owndecl_vs_reexport_rust/facade_owndecl_vs_aliased_reexport_rust/self_alias_reexport_rust/facade_owndecl_vs_reexport_ts/sourceless_alias_export_ts_no_decl_edge + gate-5 facade_owndecl_vs_{pubcrate,bracegroup,glob}_reexport_rust_no_decl_edge + xfile_tests shape units (glob_reexport_poisons_own_decl_bind, restricted/bare_module/self_group/pub_extern_crate coexistence) + same-file ambiguous_multi_decl_target_* + split_origin_reexport_no_decl_edge_file_edge_present. REMAINING candidate-source gaps (never-guess/routed, NOT closed): bage emits ZERO Python export rows → a Python import-rebind facade (`def X` then `from a import X`) is a wrong-target risk (own decl reads false-Unique, no branch to poison it); a top-level re-export redirecting a MEMBER-suffix import (`use crate::m::E::V`) keeps a wrong-target FILE edge to the chased terminus (gate-5 MAJOR); nested-module scope-less export rows are file-wide (NIT, non-compiling-consumer only); MACRO-EXPANDED exports (a `pub use`/`pub` item generated by a `macro_rules!` body or proc-macro — `macro_rules! rex { () => { pub use crate::a::X; }; } rex!();`) are INVISIBLE to tree-sitter (bage v0.8.4 rust_exports queries `(use_declaration)` facts.rs:455; macro body = opaque token_tree), so the chokepoint sees owns=true/branches=[]/has_glob=false → false-Unique and mints a WRONG-TARGET decl edge to the facade's own like-named decl (gate-5 XH3-seal MAJOR; same candidate-source-hole family as the Python zero-rows gap but WRONG direction, not conservative). Resolver src-layout: resolve_rust binds a pure `src/` crate root, a flat root binds the bare form, and BOTH forms coexisting at one base → Ambiguous(CrateRootAmbiguous) never a silent src-first win (rust_src_layout_prefers_src_over_root_twin); workspace multi-crate `crates/<c>/src/` roots stay a separate unit. OVER-SUPPRESSION MISSES (axis A, conservative — MISS never fabricate): (a) file-global same-file-decl guard drops a LEGIT fn-scoped re-import (over_suppression_global_guard_drops_scoped_reimport); (b) local_import_index file-level → two sibling fns each `from a import x` collapse to Ambiguous, both edges lost; (c) @overload/multi-def origin in ambiguous_decls → legit importer use suppressed. COARSE-FROM (containment-true, never false): use in a TS method attributes FROM to the enclosing CLASS (method_definition absent from decl_spans; ts_method_use_coarse_from_*); the Python decorated-method case is the SAME class (decorated_definition Transparent; py_decorator_use_coarse_from_attributed_to_class). Enumerated in ts/py/go golden references.known_gaps.","real fix = bage-side scope binding of the 3 probed TS constructs (nested enum, internal_module, using) so the use resolves LocalBinding/Undecidable; over-suppression fix = carry bage occurrence-scope through so a scoped import beats the file-global guard/index + treat identical duplicate providers as one Member; coarse-FROM fix = add the method/decorated-method span to decl_spans. hylla axis-A guard stays defense-in-depth for the top-level subset only; axis-B target uniqueness is proven ONLY over bage-emitted export facts (§8c) + the top-level decl index — NOT a universal structural close: route the remaining candidate-source gaps as their own units — bage-side Python export-row synthesis (or fold Python top-level ImportFacts into the chokepoint as branch candidates), member-suffix re-export chase = emit the file edge to the RESOLVED start file not the chased terminus, bage nested-module scope on ExportFact, macro-expanded exports = bage-side roadmap only (module-level macro_invocation-presence fact → opt-in uniqueness-poison on the export axis; heavy precision cost, doc-first — bage facts.rs:2163 poisons macro_invocation on the OCCURRENCE axis G7 only, never the export axis)","bage-side per-grammar scope-binding units + occurrence-scope exposure + method/decorated-method FROM-span + Python export rows + nested-module export scope + macro-expanded export-axis poison (roadmap); hylla member-suffix chase fix; next bage release train — probed TS residuals + Python import-rebind are false-Extracted (fabricate), the over-suppression + coarse-FROM classes are false-negatives/precision misses (never fabricate)"
  AF1,"fuzz SARIF + PDF ingest w/ hostile inputs","audit was static-read only; untrusted-input panic behavior on malformed bytes unverified (memory-amplification on huge PDFs unconfirmed)","gdd-e2e lane hardening slot (Wave 4) — cargo-fuzz targets on sarif_ingest + doc loader"
  AF2,"rust-analyzer pub-item cross-crate dead-code sweep","audit confirmed dead DEPS only; dead pub ITEMS need findReferences per symbol across 25 crates","scripted LSP sweep unit, any idle wave"
  AF3,"cargo-bloat per-crate byte snapshot + CI diff","cargo-bloat not installed during audit; size deltas are estimates","install + snapshot with Q3 size regression telemetry; then diff in CI"
  AF4,"MCP stdio param-validation depth (rmcp deser boundary: every tool param range/size-bounded?)","only tool-layer files sampled in audit","U5 registry-parity unit touches same surface — fold check in"
```

## Pre-existing open quality questions (carried from CLAUDE.md, still live)

Cross-domain edge precision (blind eval + precision@budget) · PDF section hierarchy (PDF ingest
builds page chunk nodes today; section structure above them is the open quality question) · prompt-injection hardening (fence ⟪HYLLA_DATA⟫ ratified; adversarial eval
pending) · human-in-the-loop curation surface.

## W9/G14 closeout residuals (2026-07-14, DL-39; all agent-caught, none blocking)

```toon
w9g14_residuals[10]{id,what,why_deferred,unblocked_by}:
  WG1,"CLOSED: eviction closes incident edge windows (apply.rs close_incident_edges on the evict path). Re-open only for an independently demonstrated residual case","read-side endpoint-existence defenses (read_node_at/node_exists_at) remain in place","a demonstrated residual"
  WG2,"CLOSED: lagom's ArgPolicy::Forbid refuses a call carrying an argument by name; the authority compiler forbids version_pin and version_range on every pair-shaped tool, and verify_authority_pins checks the forbids. A full-triple tool's version_range stays the ceiling's to declare, bounded server-side by authority_gate (upper <= pin)","—","re-open only for a demonstrated residual"
  WG3,"AFTER MVP (DL-417): codex mcp_tool_call parses to Raw; omp text mode emits no tool events — audit tool-call counts undercount for those harnesses","H5 parser-normalization unit, out of W9 scope; claude stream-json path is complete","parser unit any wave; audit agent reads full stream regardless"
  WG4,"fusion spawn_agent transports authority but discards returned audit_run_id (no AgentPromotedToAudit for fusion sub-agents)","emission needs EventEmitter threading through naive.rs/bage.rs callers (out of W9-C allowlist)","small workflow unit"
  WG5,"resume-cache key (run_id,step_key,input_hash) omits authority — same run_id reused across artifacts would replay stale steps","pre-existing; run_id documented as unique-run namespace so contract holds","fold into workflow_defs/W1b persistence review"
  WG6,"historical vector retrieval: node_embeddings HAS version_start/version_end (vector.rs), but MCP vector search is HEAD-only and refuses a historical pin, version_range and cursor. Do NOT re-plan the version-column migration","the read-side historical query is unbuilt; the refusal is loud, not silent","a vector read path that honours temporal pins"
  WG7,"Wm/Wg tools' READ legs not in the B5 conformance sweep (R/RProjection only)","write-leg authority = G14-C (GDD group); their reads funnel through resolve_authority already","G14-C lands the write contract + sweep extension"
  WG8,"B5 behavioral legs exercise the shared resolve_authority funnel, not each tool body — a future R tool with correct schema but a funnel-skipping body escapes behavioral detection","rmcp client feature absent from pin (no per-tool JSON-RPC round-trip in-crate); schema leg + U5 parity + review remain the catch","G12 no-builtin-tools e2e + potential rmcp client-feature test dep"
  WG9,"RESOLVED as a measured goal rather than a hard limit: the full-CLI and slim-sidecar size goals are owned by HYLLA.md §3 (DL-314); Q4 owns the slim-sidecar rebaseline","Q3 xtask regression tripwire LANDED; the checkpoint passes with single-digit-percent headroom — re-derive the current figure from `cargo xtask size`, never from this row","closed as a measured full-CLI goal; Q4 owns the slim-sidecar feature matrix/rebaseline under DL-111"
  WG10,"Engine<WorkflowAgentSpawner> literal-Engine live e2e impossible from hylla-harness (EventEmitter needs hylla-settings dep)","spawner keystone e2e covers mint->isolate->spawn->promote->GC; Engine wrapper covered by e2e_golden vs real subprocesses","add hylla-settings dev-dep to hylla-harness if literal Engine-level live e2e is wanted"
```

## RM23 · untrusted-repo LSP behind defense-in-depth sandboxing (DL-40b, 2026-07-14)

```toon
rm23[1]{id,what,why_deferred,unblocked_by}:
  RM23,"allow LSP-assisted parsing/edge-resolution on UNTRUSTED repos (proper SPEC §1.1.11 cross-file edges for untrusted corpora)","high-value LSPs execute repo code during analysis (rust-analyzer build.rs+proc-macros, tsserver tsconfig plugins, gopls toolchain exec) — untrusted stays tree-sitter-static-only until containment is PROVEN","Hylla ships defense-in-depth sandboxing AS A TOOL (RM22 pdfium-worker class: subprocess+OS-sandbox, no network, no lagom, rundir-caged, per-server exec-vectors force-disabled, inert servers like pyright first) + verified cannot-corrupt-the-system story + adversarial sandbox falsification on the ingest surface BEFORE first untrusted LSP run"
```

```toon
rm24[1]{id,what,why_deferred,unblocked_by}:
  RM24,"COMMENT/DOCSTRING/PROSE PURGE, whole tree (Rust + TS + hooks + xtask + scripts) AND every tracked .md. Enforce HYLLA.md §8: comments say WHY, never HOW, never HISTORY. DELETE every comment that narrates what the code does, restates an algorithm, or carries decision history — dated provenance, 'corrected on <date>', 'was X now Y', 'found in round N', 'the former wording said', DL numbers as narrative. Where a comment was load-bearing because the code was vague, FIX THE CODE instead. Same for prose: strip correction narrative from every .md, carve-outs being docs/MVP_DECISIONS_LOG.md (append-only by design) and single lines genuinely needed to stop an error recurring. HYLLA.md itself carries self-violations (HYLLA.md §8 counts them). Pairs with the dead-code sweep (AF2) and the duplicate-abstraction collapse — same pass, same goal: the code IS the documentation. Deliverable includes a mechanical detector (lint or xtask check) so the rule is a gate, not a hope, since a purge with no gate re-rots.","dev-ruled 2026-08-09. NOT cosmetic and NOT a style preference: Hylla INGESTS this repo and agents generate summaries from these bytes, so a history-laden comment poisons the summary it feeds — the graph learns our changelog instead of our system. Directly implicated in the 230k-LOC size. Cannot run before MVP because it touches every crate and would collide with every in-flight unit.","FIRST POST-MVP DOGFOOD TARGET, explicitly: run it THROUGH Hylla's own GDD tools over Hylla's own graph. It is the ideal dogfood — mechanical, whole-tree, high-volume, and it makes the graph better as it goes. Sequence with AF2 and the duplicate collapse in one cleanup wave"
```

```toon
rm25[1]{id,what,why_deferred,unblocked_by}:
  RM25,"OPEN QUESTION, COMMUNITY INPUT WANTED: EXTERNAL revision schemes for non-code work. LOCAL non-code GDD is MVP (DL-322, SPEC DES-160/INV-181): a graph branch plus a temp-dir file copy, merged back only if each original's hash is unchanged since the copy was made. What stays open is sources whose revisions live OUTSIDE the local file system — an explicit remote save, a Drive revision id, a DOI/edition bump, or something else — and how history is reconstructed for sources that only expose a mutable remote HEAD (SPEC DES-162).","the local copy/hash-checked merge covers files Hylla can copy; a remote revision model needs real usage to learn from and would otherwise be invented with zero evidence","POST-MVP, and explicitly a question we want the COMMUNITY to help answer rather than one we settle alone. Needs: the DES-160 copy model shipped for code and local non-code first. Google Docs and similar mutable-HEAD sources are the motivating case"
```

## AF16 · concurrent same-committed-band ingest TOCTOU (routed 2026-07-19, DL-67)
Forward-read (pipeline.rs:478) → apply → advance are non-atomic ACROSS
concurrent ingest runs: two committed(N) ingests can both read head committed(N-1), both
succeed, the second rewrites the first's rows in place at one snapshot. Pre-existing
read-check-then-apply class (predates D1b; sol S3, byte-verified). Fix = ingest-level
per-(artifact,branch) serialization or apply-embedded forward guard. G6/G9 adjacency unit.

## AF17 · SQLite adapter Clone shares ONE connection — IMMEDIATE txn excludes connections, not clones (routed 2026-07-19, DL-69)
#[derive(Clone)] SqliteStorage (lib.rs:393) clones share the connection: BEGIN IMMEDIATE in
apply/apply_cas/advance_working_set excludes OTHER connections; concurrent ops on clones of
the same handle can enter/observe an open fold txn (partial-state reads; rolled back writes).
Pre-existing adapter-wide posture since F5/DL-5, not caller-reachable in current single-writer
wiring. Fix = per-op connection pool or a write-serializing mutex on the handle. D6/adapter-
concurrency lane.

## AF18 · edge-owner/surface discriminator column (routed 2026-07-19, DL-79)
INGEST_OWNED_OUTBOUND_KINDS (apply.rs) + INGEST_OWNED_OUTBOUND_KINDS_MIRROR (self_test.rs)
are TWO parallel literal kind-allowlists because edges carry no owner column and layering
forbids storage-sqlite→hylla-ingest deps. Durable fix = edges.owner_surface enum
{StructuralIngest, Concept, Retraction, Deps, Human} — removes both consts, ends the
kind-classification maintenance invariant, and makes mirror drift structurally impossible
(round-4 NIT: contains/references pairs have no drift-detecting contract test today).
G6/G9 adjacency.

## AF19 · lockfile-removal residue (pre-existing, noted 2026-07-19, DL-79)
Lockfile paths are routed away from the main walk (pipeline.rs:632-668) so a deleted
lockfile never enters evict_file_paths: stale open deps.Package nodes AND their depends_on
edges survive at HEAD after the lockfile is removed between ingests. Distinct from the
fixed re-added-node retirement class (fd34978). Fix = lockfile paths participate in
eviction bookkeeping or a deps-surface reconcile pass. Deps-surface lane.

## AF20 · add_edge endpoint TOCTOU — dangling edge under concurrent close (sol MAJOR-2, routed 2026-07-20, DL-81)
hylla-mcp run_add_edge grounds endpoints via get_node on its OWN conn BEFORE the EdgeOpen
txn (gdd.rs); the edge-open gate (advance.rs edge-history query) checks edge rows only and
schema has no endpoint FK → concurrent Close(endpoint) between grounding and EdgeOpen
persists a dangling edge reported as success. "Absent endpoints always fail loud" is FALSE
under concurrency. Byte-confirmed by 2 independent verifiers. Fix = endpoint existence
check inside the Immediate write txn (or endpoint FK). Mint-only MVP accepts; doc-comments
at both sites. D6/adapter-concurrency adjacency.

## AF21 · update_metadata content-anchor scope hardening (sol MAJOR-1 REFUTED — secondary note only, 2026-07-20, DL-81)
Sol's silent-clobber claim REFUTED by verifier + independent falsifier: WorkingAdvance CAS
co-anchors version_start (StaleSeq checked FIRST) + region_hash inside ONE
TransactionBehavior::Immediate txn; seq monotonic per edit → concurrent same-version apply
= typed StaleSeq, zero clobber. Retained hardening question (dev-ruled row): region_hash/
content_fingerprint anchors only the CONTENT region — whether name/locator changes should
widen the anchor (documented AF7(f) scope) is a design question for the GDD hardening
lane, not a live defect.

## AF22 · GDD trust gate not target-binding (sol MAJOR-3, routed 2026-07-20, DL-81 → D4/G14-C)
hylla-mcp gdd.rs run_* legs trust-gate params.repo_path ONLY; resolved (artifact_id,branch)
independent → trusting /repos/A while passing artifact_id "untrusted/B" writes under B.
Honest doc-comments at trust_gate + call sites landed (WF1-C1). Fix = D4/G14-C binds the
trust decision ↔ resolved (artifact,branch), not just repo_path; lagom fixed-arg pinning
mitigates arbitrary-target in real deploys. OWNED by task WF-2/D4 — this row is the
routing record, not a new lane.

## AF23 · GDD mode-2 corpus-scope convergence (sol r2 S2, PARTIAL/intentional, 2026-07-20)
resolve_meta_scope corpus:true mints Scope::Artifact(__corpus__@concepts) rows (DL-70 r5
ratified: working band rejects Scope::Corpus, sentinel-artifact riding = intended MVP
addressing); real concept nodes carry Scope::Corpus + sentinel id-PREFIX only. Residual
design question: no ratified step converges promoted GDD sentinel-artifact metadata into
the Scope::Corpus concept namespace → mode-2 legs cannot edit enrichment concept nodes;
promote never lifts scope. Convergence design = GDD mode-2 follow-up lane. Not a defect.

## AF24 · add_edge per-endpoint scope resolution (sol r2 S3, routed 2026-07-20)
Edge model deliberately permits cross-scope endpoints (edge.rs expresses: artifact-scoped
edge, CORPUS `to`), but hylla_graph_edit_add_edge resolves ONE scope and grounds BOTH
endpoints under it. WF-1 fix = typed CrossScopeEdgeUnsupported reject (not misleading
NodeNotFound) + documented same-scope constraint. Full support = per-endpoint scope params
(from_/to_ corpus|artifact_id|branch), edge.scope stays the artifact ref. Production
cross-scope edges mint via hylla-concept submit path, so no MVP consumer blocked.

## AF25 · edge-relation-kind write authority (sol r2 S1, routed 2026-07-20, DL-82 → §2.10)
ScopeBinding gates node kinds; edges gated transitively via endpoint kinds (documented,
scope.rs). Relation-kind allow/deny (e.g. permit code.Function nodes, deny `calls` edges)
waits on the §2.10 edge_family/relation_kind typed model unit — gating today's stringly
Edge.kind would be rework. D4 doc-references this row.

## AF-INMEM-WORKINGBAND · InMemoryStorage port double omits the working band (WF-2 S3, 2026-07-20)
The hylla-test-support InMemoryStorage double has NO working band by design: advance_working /
promote_working reject with the typed StorageError::WorkingAdvanceUnsupported. Contract cases
that need a working row therefore CAPABILITY-SKIP via a LOUD WorkingAdvanceUnsupported assertion
(never a silent return) — e.g. leapfrog_reject_precedes_latest_version_column_write asserts the
double rejects promote_working loud before skipping. Real promote/working-band coverage rides the
SqliteStorage port() run (hylla-storage-sqlite/tests/contract.rs), which supports the band and
executes every promote/column assertion. Building the full working-band model into the double
(seq/region_hash/promote) is deliberately NOT done (large, and the real adapter is fully asserted)
— NOT a drift hole.

## AF-PROMOTE-ROLLBACK · no partial-write txn-drop rollback witness at the port seam (WF-2 S4, 2026-07-20)
promote.rs runs a single tx.commit() with the latest_version column advance as the LAST write, and
EVERY reject (validate/band/forward/leapfrog/mapping-conflict) fires BEFORE the first write (the
mapping INSERT) — so no reject exercises a MULTI-write partial-txn rollback; that path is
structurally unreachable. leapfrog_reject_precedes_latest_version_column_write proves the guard
precedes the column write (discriminates an out-of-txn/unconditional advance), NOT a rollback. A
genuine partial-write rollback witness needs an adapter FAULT-INJECTION seam between the restamps
and tx.commit(); the opaque promote_working port offers none, so it is DEFERRED. Build only if such
a seam is added.

## AF-ORPHAN-PROVENANCE · hylla-orphan vs external/pre-existing HEAD needs durable provenance (WF-2 sol r1 F2/F5-residual, 2026-07-20)
`run_gdd_commit` cannot durably distinguish a REUSED unmapped HEAD that Hylla itself minted (a prior
`PromoteAfterCommit` orphan whose retry must record `Some(H)`) from one that is EXTERNAL / pre-existing
(must NEVER be hash-recorded as ours). Both present identically (`reused_head`, hash not in `recorded`,
carrying a graph delta). WF-2 fixes the UNAMBIGUOUS harms: F5 rejects the phantom-ordinal pure-revert
(reused + no graph delta ⇒ NoOpSession/NothingToCommit, never a minted version), and F1 makes the
hash->ordinal map injective at every write door. RESIDUAL (this row): (a) a metadata-only change onto a
truly external unmapped HEAD still records `Some(H)`; (b) finding F2 — a first orphan H1 whose promote
failed, then a NEW edit changes the tree, mints H2 atop H1 leaving H1 permanently `as_of git_hash`-
unresolvable. Both need a persisted per-(artifact,branch) orphan-commit marker written on
`PromoteAfterCommit` so a later commit can carry the orphan forward or refuse loud. This is
external-commit-detection / reconcile territory (HYLLA.md: "external-commit detection = roadmap, ingest
= reconcile path") — a design unit, not a bug-fix. The documented recovery is a retry-SAME
(`tree == base`) which DOES record H1 (orphan-retry test locks it); only edit-more-after-orphan buries H1.

WF-2 re-QA UPDATE (2026-07-20): the (4a) orphan guard now keys on RECORDED-HASH emptiness
(`!recorded_hashes.is_empty()`), NOT mere mapping-row presence — the re-QA MAJOR false-reject fix: a
HASHLESS-only history (graph-only D5c promote / MCP semver ingest, every row `git_hash: None`) no longer
bricks a first FILE commit onto a pre-existing external base (test
`tools_gdd_commit_mint_onto_external_base_with_hashless_history_succeeds`). This does NOT change the F2
residual: in the F2 orphan scenario the mapping is FULLY empty (`recorded` empty ⇒ `recorded_hashes`
empty), so the guard stays exempt either keying — H2 still mints atop the buried H1, pending the durable
orphan-provenance marker above.

## AF-GDD-EXTERNAL-WRITER-TOCTOU · commit-leg drift/mode gates are same-process-only (WF-2 sol r1 F7/F8, 2026-07-20)
The commit leg's anti-laundering drift gate (`verify_raw_hash`, coordinator.rs) reads the session file
ONCE, then `git_commit_session` reads it AGAIN to stage — a tiny verify->stage window an EXTERNAL writer
(not this MCP server, whose edits are RwLock-serialized) could exploit to sign raced bytes (F7). The
gate authenticates CONTENT only; the committed file MODE comes from live metadata, so an external
`chmod +x/-x` in the same window signs a mode change the session never made (F8). Both are the
file-first residual EVERY leg tolerates (already documented in-code at coordinator.rs `verify_raw_hash`
+ gdd.rs commit drift-gate comment), backstopped by V7 reconcile. Per the trust boundary (HYLLA.md):
GDD targets TRUSTED repos only, and external-writer races are harness-drift / reconcile-roadmap — NOT an
untrusted-exec surface. Cheap full closure (single-read stage; record+verify expected mode in the working
row) is possible but out of this batch's scope; accepted as reconcile-path residual for MVP.

WF-2 re-QA UPDATE (2026-07-20): re-QA argued F7 closes in "~3 lines" by hashing the staged `bytes` at
the `git_commit_session` upsert read (where `expected_raw_hash` is currently `..`-discarded). Refuted as
NOT ~3 lines: (a) hylla-mcp has NO `bage` dependency (verified `Cargo.toml`), so no in-crate `raw_hash`
hasher — closure needs a new cross-crate public hashing surface on hylla-gdd/bage; (b) re-hashing at
staging reorders Drift-vs-guard so it fires DURING tree-build, ahead of the (4a)/branch guards, breaking
the direct-leg guard/branch tests (which drive `git_commit_session` with arbitrary bytes + `RAW_HASH`).
The clean closure is single-READ staging (verify + stage share one read, plumbed from `run_gdd_commit`),
a coordinator refactor tracked here, NOT a 3-line patch. Remains reconcile-path residual on trusted
repos; F8 (mode) likewise pending a working-row expected-mode field.

## AF-UNMAPPEDHEAD-OBJECT-RESIDUE · UnmappedGitHead reject leaks unreachable git objects (WF-2 sol r1 F12, 2026-07-20)
`git_commit_session` writes session blobs + the target tree into the object DB BEFORE the (4a)
UnmappedGitHead guard can fire (the guard needs the built tree to know mint-vs-reuse). A rejected mint
therefore leaves unreachable loose objects — git-gc-collectible, HEAD unchanged (the zero-EFFECT witness
holds). Full zero-MUTATION would require hoisting the guard before object writes, which CONFLICTS with
the idempotent orphan-retry contract (a legitimate retry REUSES an unmapped HEAD's tree and must not be
rejected). MINOR + collectible; deferred pending the AF-ORPHAN-PROVENANCE design that would let the guard
distinguish reuse-retry from mint-onto-orphan cheaply.

WF-2 re-QA UPDATE (2026-07-20): the INDEX-residue half is now CLOSED — the (4a) guard AND the clock gate
are hoisted ABOVE `index_from_tree` (gdd.rs), so a REFUSED commit leaves the worktree index UNMUTATED
(no never-committed target tree left staged for a later manual `git commit` to land outside Hylla). Test
`tools_gdd_commit_mint_onto_unmapped_head_fails_loud_zero_mutation` now witnesses the index blob too.
Only the loose-OBJECT residue (blobs/tree written to the odb during tree-build, before mint-vs-reuse is
known) remains deferred — git-gc-collectible, unreachable, no effect.

## AF26 · lease-based automatic stale-reserve repair (sol r3 finding 1, routed 2026-07-21)
The F2 first-write reserve boot auto-reap (old `migrate::reap_stale_reserves`, run on every
`SettingsDb::open`) was REMOVED: `settings.db` is NOT single-process (a concurrent `hylla trust list`
or a second serve opening the same file), and the reap cannot tell a crash-stale `reserve_refs > 0` from
a LIVE cross-process holder — so it could clear a live in-flight ref and hand a bound root to a rival
mid-write. MVP replacement = conservative-safe + EXPLICIT: a stale ref is left in place (it blocks the
`reserve_refs = 0` unbind guard, so the binding is retained, never handed away) and is DIAGNOSABLE via
`trust_list`; the operator clears it with the caller-initiated `hylla trust repair`
(`SettingsDb::trust_repair_stale_reserves`). DEFERRED: automatic repair keyed on a per-holder
lease/owner token (PID + boot-id + heartbeat, or an OS advisory file lock on the db) so a genuinely-dead
holder's ref is reclaimed without operator action AND a live holder is never clobbered. Needs a holder-
identity column + liveness probe; out of MVP scope.

## AF27 · band-mutating remedy cross-process gate for UNBOUND serves (sol r3 re-QA MINOR, routed 2026-07-21)
`enforce_write_session` returns `SessionPinGuard::inert()` for an UNBOUND serve (no lagom identity to
compare) — so `hylla_gdd_resume`/`hylla_gdd_abandon` from an unbound serve still `session_clear`
(abandon additionally restores+wipes) a band whose pin a rival BOUND serve holds on the SAME
settings.db/hylla.db. The S2 session registry is a CROSS-PROCESS mechanism (two independently spawned
serves), so this residual is the same cross-process leg V7 reconcile owns, NOT the in-process gate; the
run_gdd_resume docstring is now narrowed to the honest BOUND-vs-BOUND scope. MVP single-serve-per-agent
(HYLLA.md §14.1) never runs a bound + unbound serve on one band concurrently. Fix = an unbound-serve
refusal on band-mutating remedies when a LIVE pin exists (needs a liveness/owner-token probe on the
`gdd_sessions` row, adjacent to AF26's holder-identity column). Out of MVP scope.

## AF28 · working_band_state has no storage-contract-suite lock (sol r3 re-QA NIT, routed 2026-07-21)
The delete-only / edge-remove-only crashed-band classification fix (working rows counted by version_end
close, not just version_start start) is locked only by a SQLite-ADAPTER unit test
(`working_band_state_flags_delete_only_and_edge_remove_only_crash`, advance.rs). `Storage::working_band_state`
defaults to `Ok(None)` (traits.rs) and the shared contract suite (hylla-test-support contract.rs) has NO
case exercising it against a band-capable adapter's delete-only close — so a FUTURE band-capable adapter
(Nebula seam) could regress the delete-only fix silently. Fix = a contract-suite case that opens then
DELETE-only-closes a working row and asserts `working_band_state` still reports the band (rides the
SqliteStorage port() run; InMemoryStorage capability-skips per AF-INMEM-WORKINGBAND). Deferred: the fix is
adapter-locked today and the only band-capable adapter is the SQLite one; add when a second band-capable adapter
lands. Not a live defect.

## AF29 · node_embeddings closed-row accumulation degrades ANN (E4B fals NIT, routed 2026-07-22)
top_k widens fetch_k to COUNT(node_id) on every call (deliberate, documented — closed rows occupy ANN slots,
NO SILENT CAPS) but closed rows accumulate unboundedly per re-embed with no compaction/GC, so ANN
degrades toward linear scan over corpus life. Fix = closed-row compaction (drop-and-reindex or
partial-index) once re-embed volume is real; measure first. Not a correctness defect — HEAD filter
stays exact.

## AF30 · concept extract-done marker is permanent + unguarded (E6 fals MINOR, routed 2026-07-22)
Marker is not snapshot-keyed: after a later ingest adds new summarizable nodes, `already_marked=true`
suppresses extract forever; `mark_extract_done` never re-checks frontier-empty; no unmark/re-open
surface exists → silent-permanent-skip class. Fix lane (E7/E8): marker carries the snapshot it was
minted at, feed treats marker-older-than-latest-ingest as stale (re-emits), + orch unmark tool.
Also AF30b: marker-id renders `<artifact>@<branch>` via segment(artifact.to_string()) —
ArtifactRef("a@b","c") vs ("a","b@c") collide (pre-existing id-scheme ambiguity class, new surface
minted here); fix = reject '@' in artifact_id/branch at ArtifactRef::validate (fail-loud, no shipped
rows carry '@'). E6 feed shape = per-artifact bool (R-class authority mandates artifact pin) —
orch-side ready-artifact ENUMERATION surface deferred to the FE/orch lane, noted not forgotten.

## AF31 · C/P authority classes have no server-side bound-spawn refusal (wave-3 sweep, routed 2026-07-22)
hylla_link_corpus (C, corpus-wide) and hylla_ingest (P, snapshot-minting) are gated ONLY by the
lagom tool allowlist (check_tool) — no runtime analog of Sm's enforce_orch_only / Wm's
resolve_authority funnel. A MIS-MINTED lagom policy granting either to a bound spawn = full corpus
read/mint or arbitrary-artifact snapshot minting with zero runtime refusal. Structural gate (lagom
never grants these to gated agents) is the ratified primary control; this is a defense-in-depth gap
only. Fix lane: C-class corpus-privilege gate rides G14-C (D4); P-class = refuse ingest under ANY
bound binding (ingest is orch/consumer-harness surface by design). Also recorded: Wm write-band
ceiling enforcement is a shared FN but per-tool INVOCATION (band only known post-resolve) — the Wm
name-inventory lock is the tripwire; a call-graph lock is not structurally expressible today.

## AF32 · RESOLVED locally: concept summary initialization is atomic (DL-115, 2026-07-24)
Commits `09cab6d` and `b7e4876` replace the routed simultaneous-MISS race with the generic
`apply_cas` `InitializeContent` intent. Physical MISS accepts only zero physical history;
legacy blank healing pins the exact observed open lineage. Both reject unrelated writes,
edges, evictions, blank/working/preclosed payloads, and stale expected state without writes.
Two independent `SqliteStorage::open_local(path)` handles prove simultaneous MISS and
simultaneous blank convergence at both storage and handler boundaries. Exactly one MISS
caller reports `created=true`; the durable summary matches that actual winner, metadata
grafts survive blank healing, and both source artifacts retain `expresses` edges. This
checkpoint is pushed/CI-green at `0c25dc1`, exact run 30148178750. AF32 itself does not
claim the separate cross-scope submit-vs-zero-member-prune invariant recorded in DL-115;
local E7b-2A commit `d6d178e` now closes that production submit path, while storage-backed
refine remains pending on implementing DL-120's approved typed atomic multi-scope transaction.

## AF33 · non-graph Playwright CORS rewriting can mask product regressions (FE3b audit, routed 2026-07-24)
Seven collected suites (`artifacts`, `kanban`, `settings-harness`, `settings-prompts`,
`transport-timeout`, `trust-gate`, and `trust`) still use legacy `allowCors` helpers that
re-serve backend responses through `route.fetch()+fulfill`, despite global native devserver
CORS. This can turn a broken product CORS response into a false-green test. Remove those
helpers in separately reviewed units of at most four files, retaining route rewriting only
where a test intentionally injects a transport fault. FE3b graph, scale, and search paths use
native CORS and do not depend on this deferred cleanup.

## AF34 · GDD graph/filesystem atomicity beyond one server instance + clones (CI race audit, DL-112, 2026-07-24)
Commit `4a482b6` closes the observed same-`HyllaServer`-instance-and-clones,
same-`(artifact_id, branch)`
DeleteFile/EditRegion divergence by taking the existing artifact GDD RwLock exclusively for
the entire delete leg. That is intentionally a bounded MVP correctness fix, not a claim of
general graph/filesystem transactionality. A delete now coarsely blocks lock-participating
mutating operations for the same artifact/branch during its body; read-only operations do
not take this lock, ordinary edits remain shared with each other, and distinct artifacts
remain parallel.

Deferred redesign scope: canonical path aliases (including symlink and case-folded aliases),
nonexistent create destinations, two-path move lock ordering, rename identity, lock-map
lifetime/eviction, independently constructed Hylla servers (in one process or multiple),
non-Hylla external writers, and a
process crash between graph mutation and filesystem mutation. A canonical path-lock map alone
does not solve those requirements and still cannot make the graph+filesystem dual write
crash-atomic. Do not replace the bounded fix with path locks until a design specifies alias
identity, deterministic multi-path ordering, cross-process ownership/liveness, and a durable
recovery protocol (journal/WAL or equivalent) with executed crash proofs. This is adjacent to
AF-GDD-EXTERNAL-WRITER-TOCTOU, AF26, and AF27; no current MVP claim depends on those broader
properties.

## AF35 · slug-only concept identity collapses homonyms/polysemy (routed to CS1, DL-113, 2026-07-24)
The current registry converges one physical concept node per slug. That is valid only when the
slug is unambiguous: equal normalized labels do not prove equal meaning. On a polysemous corpus,
the current shape can silently merge distinguishable senses, mis-target aliases, and fabricate
cross-artifact convergence.

This is not deferred past the active MVP chain. CS1's identity/API/migration contract must
land before E7b/E7c extend the landed slug-addressed refine core, and its implementation/proof
must land before E8 may claim polysemous-corpus correctness. Its design must establish stable
sense identity under an immutable human/path slug, make aliases and concept edges target a sense, return or request
disambiguation for ambiguous slug-only lookups, and specify migration/compatibility for
existing unambiguous concepts. The exact field/table/ID encoding is intentionally unresolved
until CS1 plan-time design and adversarial proof; do not smuggle a schema choice in through a
test fixture or compatibility adapter.

**Resolution update (DL-116/DL-117, 2026-07-25):** CS1 A-E2 resolves the identity, complete
zero/one/many lookup, exact/alias submit, `expresses`, pure-refine, and MCP portions of this
finding with exact corpus `NodeId`, grandfathered legacy IDs, caller-stable UUIDv4 opaque
homonyms, and no DDL/eager rewrite. AF35 is not fully closed: current analogy
prefilter/verdict/link still reconstructs endpoints from slugs. That residual remains OPEN
and is routed to E8; E7b/E7c separately own storage-backed refine/concurrency and refine MCP.

## AF36 · DL-234 override: cleanup-loss window after the candidate-apply commit (Sol r2/r3 re-QA MAJOR, routed 2026-08-23)
DL-234 rules the working-row cleanup under the explicit override into the CANDIDATE-APPLY transaction,
which commits at `crates/hylla-storage-sqlite/src/ingest_checkpoint.rs:193`. Finalization is a SEPARATE
transaction (`:235-239`, `:383-385`) per DL-135's two-transaction protocol. So a failure in pipeline
validation, report assembly, or finalization (`crates/hylla-ingest/src/pipeline.rs:1275-1295`,
`:1327-1361`) leaves the cleanup committed AND the candidate unpublished; explicit candidate abandonment
can then discard the candidate too. Net: the user's GDD working rows are gone with nothing published.
The DEFAULT refusal path is unaffected — it mutates nothing. Scope is the override arm only.
Fix = either ONE apply+publish transaction, or durable deleted-row undo state that
`abandon_ingest_candidate` restores. Neither is ruled; DL-234 deliberately leaves this open. Out of
MVP scope unless the override arm ships before the single-transaction shape.

## AF37 · write-gate residuals a parse-level boundary cannot close (Sol plan-QA, routed 2026-08-23)
`GF-B1`/`GF-B2` close two containment bypasses and two fail-open paths in `.claude/hooks/subagent_gate.py`,
but the gate parses SHELL TEXT and is not OS-enforced — `docs/cascades/FORMAT.md:145` already concedes
this. These remain OPEN after gate-fix lands and MUST NOT be assumed closed by it:
(a) **hardlinks** — `ln` is validated on its LAST operand only, so an in-scope link can mutate an
out-of-repo inode and `realpath` cannot detect it; (b) **same-command symlink creation** — every
segment is validated BEFORE execution, so `ln -s` followed by a write sees a nonexistent lexical
target at validation and follows the new symlink at execution; (c) **unenumerated mutators** — any
command absent from `MUTATING_CMDS` falls through ALLOW; (d) **`mv` source** — only the destination is
checked, though moving an out-of-repo source mutates its directory; (e) **the `cd`-then-write escape** - SEPARATORS splits on `&&` and `cd` is in no table, so a segment can change the shell cwd and a later segment writes a relative in-scope path outside the repo. Resolving relative targets against a fixed root CANNOT see this: it is segment ordering, not path resolution. Needs cross-segment cwd tracking or a fail-closed on `cd` for confined personas; (f) **client-supplied `cwd` on the VALIDATOR-EXEMPTION path** — `REPO_CWD` derives from the hook
payload, which is trusted input, and still governs `_is_validator_run`; (g) **malformed payload** — when the payload
itself fails to parse, `agent_id` is never read, so no confined/unconfined discriminator exists and the
gate MUST allow rather than brick the main loop; (h) **non-`cas_` agent types** — `GF-B2` makes an
unrecognised `cas_*` persona fail CLOSED, but built-in harness agent types keep today's
unconfined-unless-listed behaviour, because confining them would break the shipped `Explore` case at
`.claude/hooks/subagent_gate_test.py:127`; (i) **the deny path itself can raise** — after
`GF-B2`, a `deny()` inside the exception handler that fails (a broken stdout, for instance)
escapes `main()`, exits non-zero, is non-blocking, and therefore ALLOWS a confined persona.
Narrow, but the same fail-open class `GF-B2` exists to close; (j) **the `.json` node-record
exclusion is LEXICAL while containment is RESOLVED** — `_confined` tests `.json` on the
normalized text but decides ancestry on the realpath'd target, so a PRE-EXISTING symlink inside
the root aliasing a node record defeats it in two allowed segments: `ln -s <record>.json
docs/cascades/r` (validated on its last operand, in scope) then a write to `docs/cascades/r`
(lexically not `.json`, resolving under the root). The record is then rewritten outside
NODE_WRITER. IDENTICAL under the pre-`GF-B1` code, so it is pre-existing, not introduced —
distinct from (b), which covers SAME-COMMAND symlink creation. Fix = apply the `.json` test to
the resolved target as well as the lexical path; (k) **the EXECUTION cwd is assumed, never
known** — `_confined` resolves a RELATIVE target against `REPO_ROOT`, but the shell runs
wherever it runs. Measured: with the payload cwd at `<repo>/crates`, `cat > docs/cascades/x` is
ALLOWED while the write really lands at `<repo>/crates/docs/cascades/x`, outside the write root.
**This needs NO preceding `cd`, so (e) does not cover it** — (e) is segment ordering, this is the
INITIAL cwd. Pre-existing: the old lexical `startswith(WRITE_ROOT + sep)` test allowed it too.
It is why (f) may NOT be described as scoped to `_is_validator_run` alone. Fix = resolve against a
VALIDATED execution cwd, or refuse relative write targets when that cwd is not the repository
root. Same root cause as (e); an OS-enforced boundary closes both.
Real fix = an OS-enforced boundary (the settings sandbox `denyWrite`, per `HYLLA.md` §1's isolation
bullet), not more shell parsing. Out of MVP scope; the parse-level gate stays a defence-in-depth layer
and its documentation must keep saying so.

## AF38 · check_nodes.py bypasses that require a HOSTILE record author (Sol build-QA, dev-ruled deferred 2026-08-25)

Three executed bypasses of the cascade node validator. All reproduced by the orchestrator against
the CLOSED, GREEN `docs/cascades/06-2026-08-24-gate-fix` directory — copied to a temp dir, one field mutated, the
shipped checker re-run. **Deferred by dev ruling because every one requires an author to write a
record that is wrong in a way no honest mistake produces.** The two ACCIDENT-mode findings from the
same lens were NOT deferred: they became `SE-B5` (interior-`..` escape) and `SE-B9` (seal coverage
shrinks to fit).

**(a) `blocked_by` as a JSON object bypasses every ordering rule.** `check_nodes.py:45-47` and `:138`
iterate the value and receive dict KEYS, which happen to be the blocker ids, so the graph resolves
and validates. Nothing type-checks a node record before the rules read it. Reproduction:
`GF-B2.blocked_by = {"GF-B1": true}` → `RESULT: GREEN`. Fix = validate the shape of the fields the
rules read (`blocked_by` `list[str]`; `id`/`kind`/`structural_type`/`cascade` `str`) before the rule
loop. **Add TYPE checking only — making an optional field required would RED live directories.**

**(b) The `cascade` field is never compared to the directory.** Seal discovery and the reachability
walk (`:190-202`, `:229-237`) are directory-global. A record claiming membership in another cascade
still satisfies — and can satisfy — this one's rules. Reproductions, both GREEN:
`GF-SEAL.cascade = "other-cascade"`; `GF-B1.cascade = "other-cascade"`. Fix = derive the expected
value from the directory basename and say so in the message, so an author reading it does not have
to guess which of the two strings is authoritative. The cascade ROOT carries `cascade` too and is
not exempt.

**(c) `twin_defect` checks that a kind IS a QA lens but never WHICH lens.** Two
`qa-falsification` twins therefore satisfy the pair. Reproduction: both `GF-B1` build-QA twins set to
`lens: falsification` + `kind: qa-falsification` → `RESULT: GREEN`. Fix = key on
`kind == f"qa-{lens}"`. **Scope precisely: the build arm ALREADY rejects a non-QA kind** — a build
twin mis-kinded `research` correctly reports `kind is 'research', not a QA lens`. Only lens IDENTITY
is missing here. The PLAN arm is the one with no kind check at all, and that is `SE-B9`, a different
call site; an executed probe separated them after Sol reported them as one class.

**Threat model, stated so this can be re-opened honestly:** the validator's job is to catch honest
mistakes by cooperating authors. There is one author. If cascade records ever become multi-author,
or machine-generated from an untrusted source, (a)-(c) are re-opened as a set — (a) first, because it
is the one that voids every other rule at once.

## AF39 - check_nodes.py residuals requiring a hostile author or a racing filesystem (Sol build-QA on SE-B5, dev-ruled deferred 2026-08-25)

Two further findings from the SE-B5 falsification lens, deferred under the same accident-vs-adversary
rule that produced AF38. The two ACCIDENT-mode findings from the same verdict were NOT deferred: the
rglob containment hole folded into `SE-B5a`, and the case-insensitive false positive into `SE-B5b`.

**(a) The containment gate is TOCTOU-vulnerable.** `_resolve` decides on one `resolve()` at check
time and then reads through a separate path. Sol executed the exact function in memory: `resolve` ->
inside, symlink swap, `read` -> outside, returning `('ok', 2)`. Fix = resolve ONCE and perform
`is_file`/read through that same resolved handle. Requires an attacker able to swap a symlink between
two statements of a local validator, against a repo they already control. **The real fix is an
OS-level boundary, not more path logic** - the same conclusion AF37 reached for the write gate.

**(b) A NUL byte in a ref CRASHES the checker instead of reporting.** A ref carrying a JSON NUL
escape raises `ValueError: lstat: embedded null character in path` out of `resolve()` at the
context_block site. It is a CRASH, not a bypass - the checker fails loud and validates nothing
further, so it cannot launder a bad record through. Fix = reject NUL bytes explicitly and convert
`resolve()` OSErrors into a named validation problem. Worth doing whenever that code is next touched;
not worth a droplet, because a node record containing a NUL byte is not something an honest author
produces.

**Re-open trigger, both:** the same as AF38 - cascade records becoming multi-author or
machine-generated from an untrusted source. (b) additionally re-opens if any automated pipeline ever
runs the checker unattended, where a crash is a silent skip rather than a visible failure.

## AF40 - a cascade directory with ZERO `kind: plan` nodes has a vacuous seal (SE-B9 build, dev-ruled deferred 2026-08-25)

SE-B9 made seal coverage derive from every `kind: plan` node's EXPECTED twin ids instead of from the
twin records present, so deleting or re-kinding a twin no longer deletes the seal's obligation to
block it. One shape survives: if a directory contains NO `kind: plan` node at all, the derived set is
empty and a seal with no blockers passes.

Executed by the SE-B9 builder against a throwaway copy of `docs/cascades/06-2026-08-24-gate-fix`: twins deleted,
seal emptied, AND `cascade.json` plus `GF-P1` demoted off `kind: plan` -> `nodes=12 qa_nodes=6
problems=0 RESULT: GREEN`.

**Deferred because it is ADVERSARY mode.** Reaching it requires re-kinding the cascade ROOT, which no
honest author does - the root is `kind: plan` by construction, and demoting it is the same
mis-kinding move already inventoried as AF38(c). It is listed separately because the FIX is different:
AF38(c) wants a kind check, this wants an existence rule.

**Closing it needs a rule of a different shape**, either "a cascade directory must contain at least
one `kind: plan` node" or "a seal's blocker set may not be empty". Either is a third
symbol on top of SE-B9's two and would have pushed the droplet over the DL-143 bar, which is why the
builder reported it rather than building it - the correct call.

**Re-open trigger:** the same as AF38 - cascade records becoming multi-author or machine-generated.
Also re-open if a cascade is ever legitimately created with no planner node, because then the empty
derived set stops being a tell and the rule has to distinguish the two cases.


## AF41 — `check_nodes.py` containment is TOCTOU-separated from the read

**Found independently by TWO Sol falsification lenses on 2026-08-26** (`SE-B4`, `SE-B5` twins), which
is why it is recorded rather than argued about. Both traced the same separation from real bytes.

`_contained()` resolves the path (`q = p.resolve()`), and `_resolve()` then SEPARATELY runs
`p.is_file()` and `_nlines(p)`, where `_nlines()` REOPENS the pathname with `read_text()`. **No opened
-file identity is bound to the containment decision.** Retargeting an in-repo symlink between the
containment check and the read makes the checker read an outside file and return `('ok', nlines)`.
The same separation exists on the `anchor_text` path. `@lru_cache` on the containment helper
additionally preserves a stale decision across calls. **RE-DERIVE every line number — this file has
shifted three times and every stale anchor so far was caught by `anchor_text` rather than by a reader.**

**Deferred because it is ADVERSARY mode.** Exploiting it requires an actor swapping a symlink inside
the repository during a checker run. The checker is dev tooling reading a repo its own author
controls; there is no untrusted input on this path, and HYLLA.md's trust boundary puts repo-editing
surfaces on the TRUSTED side by definition. An accidental symlink swap mid-run is not a failure mode
anyone has produced.

**What would close it:** bind the read to the containment decision — `os.open` the path once, `fstat`
the descriptor, verify containment against the OPENED file rather than the name, and read from that
descriptor. That is a different shape from the current name-based check and would exceed the DL-143
budget of any droplet now in flight.

**Re-open trigger:** the checker being run against a repository the operator does not control — CI on
untrusted forks, a shared multi-tenant checkout, or the checker being lifted into the PRODUCT, where
ingestion explicitly targets untrusted sources and this stops being adversary-mode at all.

**Do NOT conflate with the accident-mode grammar defects found in the same round** — `/./` and `//`
prefixes bypassing the reference regex, unchecked tail boundaries accepting `SPEC.md:5x`, and a head
wrong-bind through `(`. Those fire on an ordinary typo with no attacker present, and they are fix
droplets, not deferrals.

---

## AF42 — non-discriminating substring assertions, repo-wide sweep

**Class:** `assert!(x.contains("some_key = "))` locks nothing when a LONGER key in the same document
contains that substring. Measured instance: `contains("timeout_ms = ")` was satisfied by
`connect_timeout_ms = 5000`, so deleting the real request-timeout declaration left every test green
while the production resolver hard-rejects the missing key.

**Why deferred rather than swept now:** 185 `assert!(…contains(…))` sites exist across `crates/`, and
the overwhelming majority are legitimate — error-message and rendered-output checks, where
containment is exactly the intended semantics. The at-risk subset is narrow and specific: an asserted
KEY-LIKE substring in a document that also declares a longer key sharing that prefix. Sweeping all
185 by hand is neither droplet-sized nor honest work; most would be touched for nothing.

**Falsifiable predicate for the sweep:** for each asserted substring `S` in a test over a generated
document `D`, flag the site when some other line of `D` contains `S`. That is mechanically decidable
and does not need a human to read all 185.

**What would close it:** a check that applies the predicate above across the test corpus, plus fixes
at whatever it flags. Anchoring on the whole line, on a parse, or on a value read back through the
production reader all discriminate; containment does not.

**Already fixed, do not re-open for these:** the `hylla-test-support` embedding-declaration fixture
(MV-D-b3a).

**The test for the class:** *could this assertion tell the difference?* — asked before any other
review question, because an assertion that passes either way locks nothing.

---

## AF43 — a rejected ingest leaves orphan blobs, unreported

**Measured, cross-family lens, byte-verified:** document loading runs at
`crates/hylla-ingest/src/pipeline.rs:938-947`, BEFORE the missing-declaration guard at `:1125-1128`.
The PDF loader writes the raw document and rendered page images
(`crates/hylla-doc/src/loader.rs:177`, `:197`) through `FsBlobStore`, which creates directories and
files (`crates/hylla-blob-fs/src/store.rs:173-194`). So a PDF carrying nonempty page text stores its
blobs, builds an eligible `doc.Page`, and then returns `MissingEmbeddingDeclaration` without
publishing any graph.

**What is NOT wrong here.** The guard's own claim — zero candidate nodes written, no partial
publication — HOLDS. The same lens confirmed the useful negative: no other pre-guard journal,
checkpoint, snapshot/version, or activation write exists. Blobs are content-addressed, so an orphan
is inert and a later successful ingest of the same bytes reuses it rather than duplicating.

**What IS wrong: it is UNREPORTED.** A durable side effect that survives a hard-fail and appears in
no error, no report, and no journal is precisely the silent behaviour fail-loud exists to prevent.
The rejection tells the caller nothing was published; it does not tell them bytes were kept.

**Why deferred rather than fixed in a droplet:** the fix is a design choice, not an edit. Either
blob writes become two-phase and roll back with the ingest, or the rejection carries the blob
manifest so the caller can decide, or blob GC becomes a real lifecycle with a sweep. All three reach
well past any droplet budget and touch the blob-store seam that GDD promotion also depends on.

**Falsifiable, so the deferral cannot rot:** ingest a PDF with extractable text and no
`models.embed_content` declaration; the ingest hard-fails, and the blob root gains files that no
error, report, or journal names.

**Re-open trigger:** blob GC becoming real work, the two-phase blob commit landing for any other
reason, or a dogfood corpus accumulating orphans large enough to measure.

---

## AF44 — `hylla serve` creates a schema'd vector-less corpus before refusing to serve

**Measured, byte-verified.** `crates/hylla-cli/src/cmd/serve.rs` opens the corpus BEFORE the
missing-declaration reject. On the default on-disk route that opener runs `create_dir_all`,
`SqliteStorage::open_local` and the full `ensure_schema` DDL (`crates/hylla-cli/src/cmd/common.rs`
around `:376-397`). So `hylla serve` against a config with no `models.embed_content` leaves behind a
freshly created, fully schema'd, vector-less corpus database that no error, report, or journal names.

**Same class as AF42's sibling AF43, one layer up.** There, document blobs are written before the
ingest guard; here, a database file is created before the serve guard. Both are durable state that
survives a hard-fail and appears in no output.

**What is NOT wrong.** No corpus ROWS are written, and the production comment says exactly that —
it claims "corpus row", which is literally accurate. The residue is also non-corrupting: a
vector-less corpus later reopened at a declared width is accepted, because the width check rejects
only when an existing dimension is present and DIFFERS. The overreach was in a QA acceptance clause
that claimed "no corpus mutation", not in the code's own claim.

**Why it went unnoticed:** the fail-loud test pins `db_path = ":memory:"`, so it exercises the arm
that touches no disk. Nothing about corpus-file creation would have to break for that test to go
red. `MV-D-c1` adds the on-disk arm so the behaviour becomes OBSERVED — locking whatever is measured
rather than asserting an absence nobody has checked.

**Why deferred rather than fixed:** making the reject precede the open means resolving the
declaration without a corpus, but the width the resolver validates against COMES FROM the opened
corpus. Breaking that ordering is a design change to the resolver contract, not an edit.

**Falsifiable:** run `hylla serve` with an on-disk `db_path` and no `models.embed_content`; the
command exits non-zero and the corpus file exists with a full schema.

**Re-open trigger:** the resolver contract changing for any other reason, or an operator reporting
confusion from a corpus that exists after a refused serve.

---

## AF45 — RESOLVED. One content-embedding resolver, tolerance moved to the call site

**Closed by MD-24, byte-verified by two independent lenses.** `rg -n 'fn
resolve_content_embedding_runtime' crates/` returns exactly ONE definition,
`crates/hylla-ingest/src/content_runtime.rs:239`. The CLI's second implementation is gone, and
`hylla ingest` now resolves through the same cascade its corpus width came from
(`crates/hylla-cli/src/cmd/common.rs` → `crates/hylla-cli/src/cmd/ingest.rs:274`).

**The asymmetry that made this hard is preserved, and is now visible.** Absent-width tolerance was
the whole reason two resolvers existed: `hylla ingest` defers a missing declaration to the pipeline
guard, which produces the better error because it carries the eligible-node count, while `hylla
serve` cannot defer since a server has no later guard to reach. That difference is real and stays.
What changed is WHERE it lives — it is a `match` at the CLI call site rather than an `Option` in the
resolver's shape, so a reader sees one contract and one deliberate exception instead of two
functions that quietly disagree.

**Falsifiable, and this is the line that went stale before:** the `rg` above returning more than one
definition, or either entry point resolving through a cascade other than the one its corpus width
came from.

## AF46 — a `null` embedding report means "no vectors" OR "cannot decode", and the caller cannot tell

**Byte-verified 2026-08-27.** `crates/hylla-ingest/src/report.rs:276-284` — `invalid_utf8()` returns
`Some(&[..])` only for `Completed`, and `None` for BOTH `EmbeddingRunReportState::Vectorless` and
`EmbeddingRunReportState::Unknown`. `Unknown` is the preserved-newer-wire-shape variant
(`report.rs:40`), i.e. a report this build could not fully decode.

So a `null` on the MCP wire carries two different meanings: *this corpus has no vector capability*,
and *this report came from a wire shape this binary does not understand*. The sibling projections
`content_embedded`, `content_rejected_over_cap` and `content_rejections` carry the identical
conflation, and their docstrings assert the VECTORLESS reading — which is the more reassuring of the
two and the one a caller will believe. `is_unknown()` exists on the report and is projected nowhere.

**Why this matters against DL-161.** EMBEDDINGS REQUIRED is satisfied by an embedding OR a persisted
and REPORTED rejection. A report the caller cannot decode is not a report; it merely looks like one
that says "nothing to report". The invariant is not violated today — no eligible node exits
unreported — but the mechanism by which a caller would DETECT a violation is the thing that is
ambiguous.

**Why deferred:** the fix is a wire-shape decision, not an edit. Projecting `is_unknown()` alongside
each field, or replacing the three-state `Option` with a tagged enum, changes the MCP contract for
every existing consumer. The droplet that found it deliberately MATCHED the sibling fields rather
than diverging, which was the right call — one field disagreeing with three would be worse than
three agreeing and being imprecise.

**Falsifiable:** an `IngestOutput` carrying `content_invalid_utf8: null` from a corpus that HAS vector
capability, where the true cause was an undecodable report. Or: `rg -n 'is_unknown' crates/hylla-mcp/`
returning zero while `report.rs` still defines it.

**Re-open trigger:** any wire-shape version bump on `EmbeddingRunReport`, a second binary version
reading another's reports, or the first consumer that branches on a `null` embedding field.

## AF47 — the MCP caller cannot reconcile the embedding arithmetic from the wire

**Byte-verified 2026-08-27.** `nodes_seen`, `eligible_count` and `prepared_count` live on
`EmbeddingRunReport` and are absent from `IngestOutput`. The accounting that makes DL-161 checkable —
`eligible = prepared + ineligible + invalid_utf8`, and `prepared = embedded + rejected_over_cap` — is
validated INSIDE `hylla-ingest` (`crates/hylla-ingest/src/report.rs:706-760`).

So an MCP caller cannot independently verify the invariant it depends on. It receives the per-node
rejections and the embedded count, and must TRUST that the producer's own validation ran and passed.

**Why this is worth a record rather than a shrug.** HYLLA.md §1 says verify by reading rows, never a
success report. The MCP surface currently offers callers only the success-report form of this fact.
An external consumer — the very audience the MCP surface exists for — has no way to do what we tell
ourselves to do.

**Why deferred:** adding three counts to `IngestOutput` is trivial; deciding whether they are the
RIGHT three, and whether the wire should carry a reconcilable ledger rather than loose counts, is a
contract question. It also interacts with AF46: counts projected through the same `Option` collapse
would inherit the same ambiguity, so fixing this before AF46 would bake the conflation in deeper.

**Falsifiable:** an ingest whose internal validation is disabled or wrong, producing an `IngestOutput`
that no consumer-side check could distinguish from a correct one.

**Re-open trigger:** AF46 being ruled, a consumer asking to verify ingest completeness, or any change
to the `eligible = prepared + ineligible + invalid_utf8` identity.

## AF48 — `hylla_search` is classified `mutating: false` while it writes activation rows

**Byte-verified 2026-08-27.** `crates/hylla-mcp/src/registry.rs:133-138` declares `hylla_search` with
`category: ToolCategory::Read`, `mutating: false`, `authority: AuthorityClass::R`. But
`crates/hylla-mcp/src/tools/search.rs` defaults `reinforce` to TRUE and the tool then calls
`storage().record_activation(&served_ids, now)`. A caller who reads the registry classification and
concludes "this tool writes nothing" is wrong.

**The defensible reading, and why it is not enough.** Activation is by HYLLA.md §1 a NON-versioned
side-table that never passes through `apply()` — deliberately outside the versioned graph. So
`mutating: false` is arguably true *of the graph* and false *of the database*. That distinction is
real and load-bearing, and it is nowhere in the classification.

**Why this is an authority question, not a wording one.** `AuthorityClass` is part of the lagom
authority model — the thing HYLLA.md §1 says must be enforcement-by-construction rather than
denial-by-name. If `R` silently admits a side-table write, then the class does not mean what a
policy author reading it would assume, and policies are minted against that assumption. The fix is
either a classification that distinguishes graph-mutating from side-effecting, or an explicit
documented statement that `R` permits non-versioned side-table writes.

**Why deferred:** changing `AuthorityClass` semantics touches every profile, every policy, and the
gate that validates them. Choosing between "add a class" and "document the existing one" is a
design ruling.

**Falsifiable:** a policy author restricting an agent to `AuthorityClass::R` tools and expecting no
database writes, then finding `activations` rows written by that agent.

**Re-open trigger:** any change to `AuthorityClass`, the first policy that gates on `mutating`, or a
second read-category tool acquiring a side effect.

## AF49 — a lagom description override silently discards the tool's refusal contract

**Verified 2026-08-27 against the readable sibling worktree** at
`/Users/evanschultz/Developer/hylla/lagom/main`. `crates/lagom-core/src/project.rs:129-131` implements
`DescriptionPolicy::Override(text) => Some(text.clone())` — the profile's text REPLACES the tool's
own description verbatim, with no addendum, and the tool's `restrictions` are dropped.

So an agent spawned under a profile that overrides `hylla_search` sees only the profile's ~20-word
line. It never sees the shipped contract — that vector mode requires `mode.k`, and fails loud rather
than falling back on a corpus with no embeddings, a historical pin, a `version_range`, or a `cursor`.
`crates/hylla-mcp/src/tools/search.rs` states outright that an agent predicts the tool's behaviour
from that string alone.

**The concrete scenario the lens constructed.** A researcher spawn is minted with `version_pin` fixed
to a concrete `snapshot:<N>` (lagom pins the concrete wire spelling, never `@LATEST`). An ingest
advances HEAD past `N` mid-session. Every subsequent `mode` call now returns
`VectorModeUnsupported{"a historical pin"}`, while the projected description advertises vector search
unconditionally and says nothing about the failure mode. The agent has no way to predict it.

**Why deferred:** the fix lives in the lagom projection code, not in this repo — either an override
that APPENDS rather than replaces, or one that preserves `restrictions` independently of the summary.
That is a lagom contract change, and lagom is a sibling repo with its own cascade.

**Status:** the shipped ceilings live in `settings.db` (`lagom.policy.<name>`, shipped definitions
in `crates/hylla-settings/seed/lagom_policies.json`) and every route's spawn resolves one, so these
descriptions DO reach agents. The defect is live wherever a kept tool's override omits a refusal
condition.

**Falsifiable:** a spawned agent under an overriding profile receiving a tool description that omits a
refusal condition the tool actually enforces.

**Re-open trigger:** the runtime admission leg gaining a production loader for these profiles, or any
change to `DescriptionPolicy` in lagom.

## AF50 — no production read returns a stored vector, so embedding MAGNITUDE is unverifiable

**Established 2026-08-27 while closing the composition gap.** A test now proves that every persisted
embedding row carries, per component, the direction the runtime's `Embedder` produced — read back
through the production `VectorIndex::top_k` surface by querying with basis vectors, since
`crates/hylla-storage-sqlite/src/vector.rs:1508` sets `score = 1.0 - vector_distance_cos(..)`, i.e.
cosine similarity, and a query of `e_i` therefore returns component `i` of the NORMALIZED stored
vector.

**What that leaves unproven: magnitude.** Cosine is scale-invariant. A persistence path that
multiplied every component by a constant `c > 0` would pass every test in the repo.

**Why it cannot be closed in a test.** `VectorIndex` exposes exactly three methods — `dim`, `top_k`,
`apply_embedding_outcomes` — and `SearchHit`
(`crates/hylla-model/src/search_types.rs:83-93`) carries `id`, `kind`, `name`, `language`, `score`,
`veracity` and no components. **There is no production read that hands back a stored vector or its
norm.** The builder that found this deliberately refused to add a `cfg(test)` accessor to production
storage, which HYLLA.md §8 forbids outright — product behaviour must not exist only behind
`cfg(test)`. That refusal is correct and is why this is a record rather than a patch.

**So this is a PRODUCTION-SURFACE question, not a test gap.** Deciding it means deciding whether the
storage port should expose stored vectors at all. There are real arguments against: it widens the
`Storage` trait for a verification-only need, and every adapter must then implement it.

**Does it matter?** Partly. For retrieval it does not — cosine ranking is unaffected by a uniform
scale. It matters for anything that reads magnitude as signal, for a future metric that is not
scale-invariant (dot-product or Euclidean), and for detecting a corruption class that currently has
no oracle anywhere.

**Falsifiable:** an ingest path scaling all components by a constant, published to the corpus, with
every existing test green.

**Re-open trigger:** a non-cosine distance metric being adopted, `VectorIndex` gaining any read that
returns components, or a defect suspected in the embed→persist path that direction alone cannot
localize.

**Adjacent, smaller, same record:** the per-component assertion carries a `1e-6` float tolerance
(f32 storage, f64 distance, cast back to f32). It is not a similarity threshold — the comparison is
per-component against an independently derived expected value — but it is not bit-exact, so a
corruption below tolerance is invisible.

## AF51 — "the desktop app ALWAYS LAUNCHES" is true of a broken ROUTE and false of a broken WIDTH

**Established 2026-08-27 by a build-QA proof twin, orchestrator-confirmed.** The developer ruling
behind the deferred-typed-refusal leg is that the Tauri shell must always start, and that a
declared-but-unresolvable content-embedding route surfaces at INGEST carrying its real
`ContentRuntimeError` rather than aborting startup. That is implemented and verified:
`app/src-tauri/src/hylla.rs` consumes the resolver's `Err` as a value into
`with_unresolvable_content_embedding`, with no `?`, no `return` and no `unwrap`/`expect` between the
resolve and the `Ok(HyllaState { .. })`, so `init_state`'s `expect` cannot fire on that cause.

**But the route is not the only declaration that can be broken.** `app/src-tauri/src/hylla.rs:261`
still `?`s `models::resolve_optional_embedding_dim`, so a malformed embedding WIDTH declaration
propagates out of `build_state_from`, `init_state` `expect`s it, and the whole terax shell — terminal,
editor, git surfaces, all unrelated to embeddings — fails to start, with the real cause only on
stderr where no desktop user reads it.

**This is intended behaviour, not a regression.** It is the pre-existing dimension-first design
(DL-88/DL-89): the corpus vector index is rendered at a declared width, so a width that cannot be
resolved has no safe default to defer to. It is test-locked by
`build_state_from_missing_width_fails_before_creating_any_path`, which passes.

**What is NOT settled is the inconsistency.** Two declaration errors of the same family now behave
oppositely: a broken route defers to ingest with a typed cause, a broken width kills the shell. The
argument that produced the deferred-refusal ruling — that a grafted desktop shell is a different
product from a devserver, and must not take unrelated surfaces down over one subsystem's
configuration — applies to the width case verbatim. Nobody has ruled on whether it should.

**Why deferred:** reconciling them is a product decision, not an edit. Deferring the width error means
deciding what the corpus index is rendered at when the declaration is unusable — open the DB at no
width and refuse every embedding operation with a typed cause, or refuse to open the corpus while
still launching the shell. Both are real designs with real consequences for DL-161.

**Falsifiable:** a malformed `models.embed_content.embedding_dim` in the Tauri cascade preventing the
desktop app from starting at all, while a broken provider route in the same cascade lets it start.

**Re-open trigger:** any change to the dimension-first design, a second declaration error acquiring
deferred handling, or a user report of the desktop app failing to launch on a config error.

## AF52 — the fe-api `compile_fail` doctest seal passes VACUOUSLY, and the gate now depends on it

**Found twice, independently, from different directions:** once by an orchestrator read of the pair,
once by the droplet that wired doctests into `cargo xtask ci`.

`crates/hylla-fe-api/src/dto.rs` carries a `compile_fail` doctest sealing
`FeError::UnresolvableContentEmbedding` against construction from outside the crate, plus a control
block that must compile. **The two blocks do not import the same symbols.** The control imports only
`FeError`; the `compile_fail` arm additionally imports `ContentRuntimeError` and names
`CorpusWidthUnresolved`. So renaming or removing that variant makes the `compile_fail` arm fail for
**name resolution** rather than for the seal it exists to prove — and `compile_fail` reports `ok`
either way. The seal cannot distinguish "the API is correctly unusable" from "the example no longer
compiles for an unrelated reason".

**Why this got MORE urgent rather than less.** `cargo xtask ci` now runs doctests, so this seal is
gated where it previously ran only under an explicit `cargo test --doc`. Gating a check that cannot
fail for its stated reason buys confidence, not safety — and a gated vacuous check is worse than an
ungated one, because it is now cited as evidence.

**The fix, when it is taken:** the control block must construct
`ContentRuntimeError::CorpusWidthUnresolved` itself, so a rename breaks the CONTROL — loudly, as a
normal doctest failure — instead of silently satisfying the `compile_fail` arm. Verify by renaming
the variant and confirming the control reds.

**Why deferred:** it needs `crates/hylla-fe-api/src/dto.rs`, outside the declared paths of the
droplet that found it, and the burn-down in progress mints nothing new.

**Falsifiable:** renaming `ContentRuntimeError::CorpusWidthUnresolved` and observing
`cargo test --doc -p hylla-fe-api` still report the `compile_fail` doctest as `ok`.

**Re-open trigger:** any edit to `dto.rs`'s error surface, or any claim that the compile_fail seal
proves the constructor is unreachable from outside the crate.

## AF53 — ~20 storage error variants are still classified as server faults at the FE and MCP surfaces

**Swept and enumerated by the droplet that fixed the first one; deliberately NOT fixed there.**

`crates/hylla-fe-api/src/api.rs` ends its error-to-status match in `_ => INTERNAL_SERVER_ERROR`, and
`crates/hylla-mcp/src/tools/ingest.rs` maps every unnamed ingest tool error to rmcp `internal_error`.
Both wildcards are CORRECT as defaults — an exhaustive match over a public error enum would break on
every upstream addition — but a large set of caller-actionable variants falls through them.

**Should be a client error (malformed caller input):** `FeError::ReleaseVersion`,
`FeError::NonCommittedSnapshot`, `StorageError::Validation`, `SnapshotVersionNotCommitted`,
`EmbeddingNonFinite`; at MCP additionally `IngestToolError::InvalidArtifactRef` and
`IngestToolError::ReleaseVersion`.

**Should be a conflict (persisted state the caller can resolve and retry):** `IngestInProgress`,
`ArtifactMutationBlockedByIngest`, `IngestDigestConflict`, `IngestStateConflict`,
`IngestNothingToAbandon`, `IngestHeadDrift`, `IngestMutationEpochDrift`, `IngestUnpublishedStateDrift`,
`IngestWorkingStateDrift`, `DuplicateGitHash`, `SnapshotVersionConflict`, `DuplicateBatchIdentity`,
`CasDrift`, `ArtifactAdvanceWorkingBand`, `WorkingBandApply`, `PromoteBandInvalid`,
`PromoteBandLeapfrog`.

**Correctly a server fault today, for contrast:** `IngestCheckpointUnsupported`,
`IngestCheckpointCorrupt`, `ArtifactMutationEpochOverflow`, the capability `*Unsupported` variants,
`Backend`, `FeError::Search(VectorUnavailable)`.

**WHY THIS IS NOT COSMETIC.** rmcp's own guidance records that clients typically render
`INTERNAL_ERROR` **opaquely** — the message is not shown. So an error carrying a remedy the operator
could act on becomes structurally unreachable when misclassified. The status is not decoration; it
decides whether the body is read at all.

**Why deferred:** roughly twenty named arms across two files, and the FE half needs a per-variant
judgement rather than a mechanical sweep. Its own droplet, or two.

**Also parked, larger:** rmcp's stronger recommendation is that "the tool ran and did not work" should
be a tool-level `Ok(CallToolResult::error(..))` rather than a protocol error at all. That changes the
`#[tool]` return shape and every ingest error path.

**Falsifiable:** any variant in the first two lists rendering as `500` or rmcp `internal_error`.

**Re-open trigger:** a new variant on `StorageError` or `IngestToolError`, or an operator report of an
unexplained 500 from an ingest surface.

## AF54 — two product bugs the e2e tier was hiding, found the moment it could run

**The FE e2e tier had never been executed in automation.** The moment `playwright test` started its own
backend, it surfaced defects that had nothing to do with the harness.

**1. The app shell renders an error alert on load, in a plain browser context.** `smoke.spec.ts:35`
fails at all three breakpoints: `[role="alert"], [data-tone="error"]` count is 1, expected 0. The text
is *"Theme authority unavailable: Malformed theme authority snapshot."* Not corpus-dependent, not
config-dependent — **every user sees an error banner on first paint.** HYLLA.md §9 makes error
surfaces an assertion target precisely so this cannot hide.

**2. A timed-out request's alert survives recovery and never clears.** `transport-timeout.spec.ts:42`,
desktop only (the artifact pane renders only at that width): the spec hangs `/graph_view` and asserts
recovery; a `"Artifact list failed / request to /artifacts timed out after 10000ms"` alert from the
same shim persists after the view recovers. A stale error that never clears teaches users to ignore
error surfaces.

**3. Order-dependent spec isolation.** A WebGL `renderer: missing` under 3-worker parallel load —
specs share mutable corpus state. `artifacts.spec.ts` no longer contributes: it provisions its own
literal scope and asserts identity rather than a count (`585dbc67`, `dfc9e138`).

**Why deferred:** each needs its own droplet against the FE, and the tier stays behind
`GATE_BLIND_SURFACES` until they close (see AF55 for the blocker that gates the rest).

**Falsifiable:** loading the app shell with no error alert present; a recovered transport error whose
alert clears.

## AF55 — the search and graph-scale specs assert against a 270 MB developer-local fixture

`search.spec.ts` pins `CANONICAL_NODE_TOTAL = 65_275` / `CANONICAL_EDGE_TOTAL = 72_896` against
`artifact_id=hylla`, and `graph-scale.spec.ts` names `FIXTURE_ID = "fe3b-e4c0-schema30-v1"` at
`.hylla/dogfood-fe3b-e4c0.db`. **`--seed-fixture` cannot produce either** — it ingests the standalone
crate `fixtures/e2e-seed` as `hylla-fixture/e2e-seed@main`, a different and much smaller artifact.

Both specs therefore SKIP rather than fail, through `skipUnlessDogfoodCorpus`
(`app/tests/e2e/corpus-scope.ts`), naming the absent scope, what the live corpus does serve, and how
to provision. A skip is honest but it is not coverage: neither spec guards anything in a default run.

The fixture file exists locally, **270 MB and untracked**. It is the DL-104 developer-ratified
versioned fixture, and specs in this tier perform out-of-process ingests that would **MUTATE** it.

**This is a corpus-authority question, not a configuration one, and it blocks the FE2 search and
FE3b scale CLAIMS — the tier itself runs green, because the two specs skip.** Three shapes, none free: serve the versioned fixture
read-only and forbid mutating specs against it; generate a reproducible fixture of comparable scale
from source; or re-pin the specs to what `--seed-fixture` actually produces and accept a smaller
corpus, losing the scale claim. `graph-scale.spec.ts` additionally has its own
`pnpm test:e2e:graph-scale` script and is the DL-107/108 canonical measurement — it arguably does not
belong in the default project run at all.

**Why deferred:** needs a developer ruling on fixture authority before any droplet can be specced.

**Falsifiable:** a search or scale number published from a run in which these two specs skipped.

## AF56 — scope-triple interning on the temporal tables

Every row of `nodes` and `edges` repeats its scope identity columns, and further temporal tables
repeat them again. Interning that triple behind a surrogate key would shrink the corpus
materially.

**It is deferred on a developer ruling about the trade, not on difficulty:** *"look up speed is
more important than db size. we want to be able to filter massive corpuses very fast. if the db
grows as a consequence, that is a good trade!"* Interning buys bytes and costs a join on the exact
path that ruling protects. Cascade 20 therefore takes the ruling's side — it adds indexes and
promotes the version stamp, and does not intern.

The repetition is real and worth revisiting once the range query is indexed and measured, because
the argument changes if the join proves free. **The column counts are not stated here** — two
independent counts of them were wrong, and `TR-SCOPE-1` is the read-only probe that owns the
measurement.

**Why deferred:** it optimizes the resource the developer ruled least important, against the one
they ruled most important, with no measurement yet showing the join is free.

**Falsifiable:** a measured range query over an interned schema matching or beating the
non-interned one at corpus scale, after `ANALYZE`.

## AF57 — the workflow-definition install path has ZERO production callers and NO owning cascade

**Routed 2026-08-31 out of cascade 21 (`run-assembly`), after an independent lens refused to accept
the out-of-scope declaration as sufficient on its own.** Its wording is the reason this row exists:
*an out-of-scope bound with no owner is indistinguishable from forgetting.*

**THE GAP, re-derived across the whole workspace including `app/src-tauri` and `xtask`:**
`WorkflowDefinition::persist` (`crates/hylla-workflow/src/lib.rs`) has seven call sites and EVERY ONE
is inside a `#[cfg(test)]` module, so it has zero production callers. `hylla_workflow::shipped`
does not exist yet. `crates/hylla-cli/src/cmd/workflow.rs` still returns its typed miss. So a
shipped workflow definition has no path into the database, and the definitions-directory path
authority is declared nowhere.

**WHY IT IS OUT OF SCOPE FOR CASCADE 21, and both legs were verified rather than asserted.** (i)
Every candidate call site is already claimed by cascade 18 (`d25`) — its path union contains
`crates/hylla-cli/src/cmd/mod.rs` and `crates/hylla-cli/src/cmd/workflow.rs` — so cascade 21 taking
one would be the two-cascades-one-file defect the seal exists to catch. (ii) The obvious alternative
site cannot compile: `crates/hylla-workflow/Cargo.toml` declares `hylla-settings` as a path
dependency, and `hylla-settings` declares only `hylla-config`, so `hylla-settings` calling into
`hylla_workflow` would close a dependency cycle. Declaring it out of scope beat relocating it a
third time into a node that then could not be built.

**Why deferred:** the gap is real but belongs to whichever lane owns the CLI workflow command
surface, and neither cascade 21 nor cascade 18 currently claims it. Recorded here so that "out of
scope" means POSTPONED WITH AN OWNER OWED rather than dropped.

**Falsifiable:** `hylla_workflow::shipped::install` or `WorkflowDefinition::persist` gaining a
production caller without this row being closed; or a cascade claiming the definitions-directory
path authority without reconciling against cascade 18's path union.

## AF60 — the settings refusal names a field the operator cannot see

`app/src/settings/sections/EmbeddingRoutePanel.tsx:453`. When a concurrent writer moves only a
timeout, the refusal says the value was *"Replaced on screen"* and names `Request timeout` — but both
timeouts live inside the collapsed `<details>` at `:717`, which the refusal branch (`:445-455`) does
not open. The visible form is byte-identical to before, so the sentence points at a control that is
not there. The panel's own `loadedFields` docstring (`:114-124`) already forbids exactly this shape
for the load note; the refusal was not held to it. **Fix:** open the section when a named field lives
inside it, or word the refusal so it does not claim visibility. Measured by the round-5 reviewer with
an executed probe (removed, tree restored). Ranked low only because it needs a concurrent writer to
appear at all; it is a Rule Zero defect — a surface saying something untrue.

## AF61 — the effort-domain prose guard is a total, so a listed file can contribute nothing

`crates/hylla-config/tests/effort_domain_is_one_domain.rs:168-173`. The anti-vacuity check asserts
`checked >= PROSE.len()` ACROSS the set rather than per file, so a file in `PROSE` that holds no tier
tokens is silently out of scope while the total is met by another file's lines. Today that file is
`crates/hylla-config/src/lib.rs` (`:33` in the list; `rg -w 'low|medium|high|xhigh|max'` over it exits
1), and `models.rs` alone supplies enough lines to keep the test green. The docstring claims the
opposite — *"a scope that found nothing agrees with every list there is"*. **Fix:** assert at least one
enumerating line PER file, or drop `lib.rs` from the list now that its refusal interpolates
`ReasoningEffort::domain()`. This is the enumeration-instead-of-range failure the repository has hit
before, in the guard written to prevent it.

## AF59 — `reasoning_effort` rides Hylla's own chat requests; the spawned-agent half is the developer's fork

**WHAT IS CLOSED — THE ADAPTER AND ONE CALLER, WHICH IS NARROWER THAN "THE HTTP HALF"
(dev-ruled 2026-09-24: wire the HTTP half now, rule on the harness half separately).** An effort
token handed to `OpenAiCompat::with_reasoning_effort` reaches the chat body as the top-level
`reasoning_effort` — the field the API it already speaks defines, so Hylla chose no policy naming it
(Context7 `/websites/developers_openai_api`, "Body Parameters > reasoning_effort" on
`POST /v1/chat/completions`: optional, accepted tokens vary BY MODEL). The adapter sends the token
VERBATIM and never filters it, because the domain is the endpoint's. ONE production caller supplies
it: `declared_client` inside `hylla_link_corpus`'s judge leg
(`crates/hylla-mcp/src/tools/concepts.rs`), resolving `models.<judge_algo_id>` out of the cascade it
builds — and that cascade holds exactly ONE layer, the `models_toml` STRING the calling agent passes
on the tool call. `response_format` reaches the wire by the identical single route.

**WHAT IS STILL OPEN #1 — EVERY OPERATOR-FACING DECLARATION ROUTE IS UNWIRED, and the tool argument
is the only one that is not.** `hylla.toml`, `settings.db`, `hylla_settings_model_set` and the
desktop Models panel all record the token and NOTHING reads it into a chat request. The settings
projection exists and works — `settings_model_layer` (`crates/hylla-cli/src/cmd/common.rs`,
`app/src-tauri/src/hylla.rs`) puts the row on the cascade, `to_layer_pairs` emits the
`reasoning_effort` leaf, and `resolve_algo_model` would resolve it — but the ONLY client built from
that cascade is the EMBEDDING route, and `/v1/embeddings` takes neither key. So an operator who sets
a tier in the app and expects a request to carry it is wrong today, which is why every declaring
surface now SAYS the row goes no further rather than implying reach it does not have. Closing this
is a design question, not a wiring chore: `hylla_link_corpus` is deliberately per-call-config with
NO server state (its `thresholds_toml` sibling documents the pattern), so making it read settings.db
changes that tool's contract and is the developer's to rule.

**WHAT IS STILL OPEN #2 — THE SPAWNED-HARNESS HALF, a SCOPE fork only the developer rules
(HYLLA §5).** How a declared tier reaches a SPAWNED CLI harness — `claude`; others are after MVP (DL-417) — is undecided.
`AgentSpawnRequest` (`crates/hylla-workflow/src/engine.rs`) and `HarnessProfile`
(`crates/hylla-harness/src/profile.rs`) carry no effort field, and no API names one: an argv
placeholder is the OPERATOR's to declare, and §1 forbids Hylla picking a flag spelling for a harness
that may rename it next release.

**THE REGISTRY, unchanged and still owed.** `ReasoningEffort` is a COMPILED set of five, which §1
already makes a defect, and the same Context7 page measures the cost: the API documents `none`,
`minimal`, `low`, `medium`, `high`, `xhigh` and `max`, so two tokens an operator may legally send are
refused by the declaration layer even though the adapter would carry them. The shape it owes is
DL-312's open registry — names seeded by a shipped default definition, an undeclared name refused
loudly — exactly as hook kinds and the audit failure taxonomy were opened. Widening the compiled enum
is the move this row exists to stop repeating, and it is a move already made here: `max` was added to
the set rather than the set being opened, which is why the falsifier below counts ANY further token
and not a particular arity.

**Every OPERATOR-FACING surface that states the boundary, so closing this row leaves no stale claim
behind.** Each copy exists only because an operator meets it at the point of use; the claim itself is
STATE and belongs HERE (HYLLA §8), which is why the Rust and TS DTO docstrings state the SHAPE only
and assert no reach. Sweep both when open #1 closes: `README.md` (the note under the config-key
table, covering `reasoning_effort` and `response_format` together) ·
`app/src/settings/sections/AlgoModelsPanel.tsx` (the effort field's `hint`, asserted verbatim by
`app/tests/e2e/settings-algo-models.spec.ts`, which is what makes that one go red when the reach
changes and the copy does not).

**Falsifiable:** a token handed to the adapter and absent from the posted chat body, or present when
none was handed over; a surface claiming a stored row reaches a request while `declared_client`'s
cascade still holds only `models_toml`; an argv spelling compiled in ahead of the ruling; ANY token
added to the compiled enum instead of opening the registry; a surface in the list above still
stating the boundary once open #1 closes.

## AF58 — the kanban board talks to running agents, and MCP is one-shot stdio

**Owner: DL-295 (dev-ruled 2026-09-06). MVP-REQUIRED, DOGFOOD-DEFERRED — the ruling is the authority
and this row exists only so the deferral is findable from the deferral index.**

**What is owed:** the kanban board communicates DIRECTLY with the orchestrator and with other agents,
which requires MCP to carry **long-lived connections with two-way communication to the harness**. The
developer's hope — recorded as a hope, not a requirement — is that a large share of human-to-agent
communication ends up happening in the board rather than in a terminal.

**Why it is not merely a feature request:** the transport does not support it today. Measured
2026-09-06 (`docs/evidence/INAPP_MCP_PATH.md`): the server is **stdio only**
(`crates/hylla-mcp/src/lib.rs:757`), request/response, spawned per harness. Pushing to a RUNNING agent
and receiving from it is a different connection model, not a tool added to the existing one.

**Why deferred:** the first dogfood run needs none of it. Under DL-294 the developer drives a harness
from an in-app terminal, and that harness speaks stdio MCP exactly as it does now. The deferral is
sequencing, not a scope reduction.

**The trap this row exists to prevent:** a dogfood-era droplet that hardens the one-shot
request/response assumption into a persisted contract or a public type, making the MVP transport more
expensive rather than merely later.

**Falsifiable:** an MVP plan omitting board-to-agent communication; a dogfood droplet baking one-shot
request/response into a persisted contract or a `pub` type; this row being cited to pull kanban work
into the dogfood scope.

## AF60 — the embedding-route save guards the PROVIDER row against a concurrent write, and not the MODEL row

**What ships.** `EmbeddingRoutePanel.save` re-reads both halves at the irreversible step and REFUSES
when the provider row it is about to write has moved since the form opened — absent then, or present
then and rewritten since (`connectionMoved`). Proven by two e2e tests in
`app/tests/e2e/settings-embedding-route.spec.ts`, each red when the refusal branch is narrowed back.

**What is NOT guarded.** The `models.embed_content` half takes the same shape and has no such
comparison: the save spreads `fresh.model?.setting` for the leaves this form has no field for, then
writes `model`, `embedding_dim`, `max_input_tokens`, `tokenizer` and `fallback_policy` from a draft
built when the form opened. A vector size or token limit written meanwhile — by another window, by
`hylla_settings_model_set`, or by the algo-models panel, which edits this very row — is put back with
no refusal and nothing said. The same failure, one row over.

**Why it is not simply the same fix again.** The provider comparison works because the five fields
are a slice of a row the form loads WHOLE when the route repoints. The model row has no such reload
path, so the honest comparison and the honest next screen both need deciding: an operator who
retyped only the model should probably not be stopped by a `margin` they never saw.

**The stronger shape, and it is a BACKEND contract change rather than a panel one.**
`crates/hylla-fe-api/src/router.rs` already exposes `create_only` on the settings upserts. A
compare-and-set carrying the row the client last read would move this guard off every client — the
Tauri command and the MCP tool are unguarded today and each would have to re-derive the refusal.
Doing it in the panel is where it is cheap; doing it in storage is where it is complete.

**Falsifiable:** a concurrent write to `models.embed_content` reverted by this panel with no refusal;
a second client (Tauri, MCP) relied on for a guard that lives only in the FE.

## AF61 — no surface serves the reasoning-effort domain, so the FE compiles its own copy

**What ships.** The Rust side is one list: a `macro_rules!` in `crates/hylla-config/src/models.rs`
emits the variants, `ReasoningEffort::ALL`, `as_str` and `from_normalized` together, and the typed
refusal interpolates `ReasoningEffort::domain()` rather than spelling the tiers out. So no second
copy exists in Rust to drift.
`crates/hylla-config/tests/effort_domain_is_one_domain.rs` covers what Rust cannot reach: it reads
`app/src/settings/sections/AlgoModelsPanel.tsx` and `app/tests/e2e/settings-algo-models.spec.ts` as
bytes and fails when either list disagrees token for token and in order, and it fails any line in
`README.md`, `models.rs`, `lib.rs`, `crates/hylla-mcp/src/tools/settings.rs` or
`app/src/lib/hylla/types.ts` that enumerates the tiers and omits one. Measured in both directions: a
tier added to the enum reddens the panel list, the spec range and the prose; a prose line one tier
short reddens on its own.

**What is owed.** A ratchet keeps copies honest; it does not make them one. The domain reaches the
browser through NO wire surface — `hylla-fe-api` serves settings rows and never the domains that
validate them — so every operator-facing list of a closed backend domain is hand-kept:
`reasoning_effort` and `fallback_policy` in the algo-models panel, `auth_mode` and `fallback_policy`
in the embedding-route panel. A served domain would also let a panel say WHY a tier is offered and
disabled rather than restating the reason in copy.

**Why it was not built here:** it is a new backend contract, and the unit that found the drift was
closing a review round on three FE defects. Scope, not difficulty.

**Falsifiable:** a fourth hand-kept copy of a closed backend domain appearing in the FE; this row
cited as a reason to widen a compiled domain rather than to serve it.

## RM35 · DECLARED INGEST SCOPE, PER PROJECT AND PER ARTIFACT TYPE (dev-ruled 2026-09-07)

**A user cannot today tell Hylla what NOT to ingest.** `hylla ingest repo <path>` walks the tree and
takes whatever the `ignore` crate does not exclude. There is no config key, no CLI flag, no
`.hyllaignore`, and no settings row — **an absence claim, verified by search 2026-09-07.** The only
lever is the ignore-file family the walker already honours (`.gitignore`, `.ignore`, `.rgignore`),
which is a repo-wide side effect rather than a declaration Hylla enforces.

**What is owed.** Ingest scope becomes a DECLARATION persisted in settings.db, **per project AND per
artifact type**, expressive enough for whole directories and for file types, and settable from the FE
and over MCP as well as the CLI. A single ingest MUST be able to override the persisted scope for
that run only, without mutating the stored declaration.

**Why it is not cosmetic.** Measured on this repo the same day: 4,631 of 6,357 tracked files are
`docs/cascades` node records and 503 more are `docs/evidence` captures, so **~80% of an ingest was
process transcripts rather than product source.** The run produced ~340,000 embedding targets across
3,551 batches and took about two hours. The cost is three-fold: wall-clock and embedding spend on
material nobody wants indexed; a graph in which a search for how Hylla works surfaces our own
planning records; and an operator with no way to say so. **"Ingest this repo" must not mean "ingest
whatever happens to be sitting in it."**

**Why deferred.** MVP has one operator who can drop a `.ignore` file, and the declaration vocabulary
is the hard part — scope interacts with artifact identity, with re-ingest, and with what a stored
scope means when it changes between runs over an existing corpus. Fixing the vocabulary to one case
before a second project exists would be the HARDCODES-NOTHING failure in a new place.

**Falsifiable:** an ingest surface that cannot express an exclusion; a scope stored in settings.db
that a single run cannot override; a per-run override that mutates the persisted declaration; this
row being cited to defer the interim `.ignore` lever, which is already in place.

## RM34 · SCOPED CREDENTIALS FOR A HARNESS OF HARNESSES (dev-ruled 2026-09-07)

**THIS ROW IS FOR THE COMMUNITY CONVERSATION. It is a deliberate roadmap commitment, not a gap
someone forgot.** Hylla asks users to bring their own harnesses and their own keys; a project that
does that owes them a credible answer about where those keys live and who can read them. MVP does
not solve it. The roadmap must say so out loud rather than let a user discover the shape by
experiment.

**The problem MVP does not have and the product does.** Hylla is a harness of harnesses. One harness
may do auth while another calls a paid API endpoint. **Different projects legitimately carry
different keys AND different endpoints for the same logical thing**, and so may different workflows
inside one project. A single process-wide `OPENROUTER_API_KEY` is the right MVP simplification and
the wrong product answer: it has no scope, so every declared route sees the same value, and the
question *"which of my keys did that spawned agent just get?"* has no mechanism to answer it.

**The standard to hold, and the reason this is not only ergonomics: HIDE KEYS EVEN FROM THE USER'S
OWN LLMS.** An agent Hylla spawns is an untrusted reader of its own environment. Today's DL-164
answer — refuse the VALUE at every write path, persist only the NAME, resolve at spawn time — is the
right invariant and does not go far enough on its own, because it says nothing about SCOPE. The
roadmap owes a per-project, per-route, and per-workflow credential binding, so a spawned agent
receives exactly the one credential its declaration named and structurally cannot enumerate the
others.

**What already exists to build on, verified 2026-09-07.** `keyring 3.6.3` ships in the desktop binary
(macOS Keychain, Windows Credential Manager) with four registered Tauri commands, and
`keyring::Entry::new(service, account)` takes both as caller strings, so nothing about the scoping
vocabulary is compiled in. `settings.db` already holds the key NAME. **Linux has no keychain arm —
its fallback is a plaintext mode-0600 JSON file — so Linux is part of this work, not a footnote to
it.** The pin is `keyring` in `app/src-tauri/Cargo.toml`.

**Why deferred:** at MVP the developer is the only user and the environment is their own shell, so
scope has no observable consequence. Building a scoped credential model before a second declared
route exists would fix the vocabulary to a case nobody has run.

**Falsifiable:** a published claim that Hylla protects a user's keys from the agents it spawns, made
before per-route scoping ships; an MVP droplet persisting a credential VALUE anywhere, including the
Linux JSON fallback; a community-facing document describing MVP's single-process-env model without
naming this row.

## RM36 · DEPRECATION AS A GATED WORKFLOW STATE (dev-ruled 2026-09-08)

A measurement, a definition, or a record that can only accumulate and never retire is a terminal
state with no defined exit — the shape DL-292 already named for `failed` nodes. The exit we built
for nodes is `supersede`; the same hole exists for evidence and would exist for any artifact a
Hylla workflow produces.

**The design, if it is ever built.** An artifact is not a file, it is a CLAIM ABOUT A PROPERTY AT A
SHA, so it declares a SUBJECT. Two artifacts sharing a subject are comparable, and the newer
supersedes the older mechanically with no human deciding. Three terminal states, never collapsed
into one another: SUPERSEDED (a newer measurement of the same subject exists), EXPIRED (the thing
measured no longer exists), REFUTED (the measurement was WRONG). The predecessor always stays — it
is the audit trail — and only a proven byte-duplicate is deleted.

**WHY IT IS DEFERRED RATHER THAN CUT.** Dev-ruled 2026-09-08: *"deprecation would NEED to ALWAYS, no
matter the model or whatever, be respected, so deprecated would need to only be reachable by select
agents."* That is the load-bearing constraint and it is an AUTHORITY problem, not a bookkeeping one.
A deprecation state any agent may set is decoration: the first model that helpfully marks something
deprecated destroys the guarantee, and nothing downstream can trust the marker again. Gating it
belongs with the lagom authority model — pinned tool arguments and a sealed policy, not a denylist
— and that is a larger design than the bookkeeping it would serve. Building the bookkeeping first
would ship a marker that looks authoritative and is not, which is worse than no marker.

**WHERE IT SHOULD LAND.** Not as Hylla-internal plumbing but as a capability offered TO users of
Hylla workflows: a declared artifact lifecycle they can adopt, with Hylla enforcing whichever
authority they declared may move an artifact between states. That keeps it on the right side of
HYLLA §1 — Hylla supplies the mechanism, the user supplies the policy.

**Interim posture, MVP.** Evidence accumulates. Nothing is swept. A near-miss on 2026-09-08 is the
reason: an orchestrator sweep of 86 apparently-orphaned files was stopped one check short of
deleting 27 MB of lens verdicts and raw audit streams, because `node.py outcome --evidence-file`
and `sol_record.py` embed verdict TEXT and write no PATH, so genuine evidence looks uncited by
construction. Until a gated lifecycle exists, deleting evidence on a citation heuristic is
forbidden.

**Falsifiable:** any MVP droplet that marks an artifact deprecated, superseded or expired through a
path an ordinary agent can reach; any evidence sweep that deletes a file on a citation heuristic
rather than a proven byte-duplicate.

## RM37 · PUBLISH `lagom` AND `bage` TO crates.io SO HYLLA ITSELF CAN BE PUBLISHED (dev-ruled 2026-09-08)

**DEFERRED, and it is not a concern for MVP — building from source works today.** Both repos are
PUBLIC, and a git dependency over public HTTPS needs no auth, so anyone who clones Hylla can
`cargo build` right now. Nothing is blocked.

**WHAT IT BLOCKS LATER, and the constraint is Cargo's, not ours: `cargo publish` REFUSES a crate that
carries git dependencies.** So Hylla cannot be published to crates.io — and nobody can
`cargo install hylla` or depend on a `hylla-*` crate from the registry — until `lagom-core`,
`lagom-config` and `bage` are published there first.

**RUST IS NOT GO, and the difference is the whole reason this entry exists.** Go resolves modules
directly from a VCS URL, so a public repo IS the distribution and nothing further is needed. Cargo
supports that shape only for source builds; the registry is a separate, required channel for
publication. Anyone reasoning from Go intuition will conclude, wrongly, that public repos suffice.

**MEASURED 2026-09-09, accept-vs-control passed** (`serde` → 200 with a User-Agent; the same call
without one returns 403, which is NOT absence): `lagom-core`, `lagom-config` and `bage` all return
**404** — genuinely unpublished, not merely unreachable.

**WHAT THE WORK ACTUALLY IS**, when it is taken: crates.io requires `description`, `license`,
`repository` and `readme` metadata on each crate; intra-workspace `path` dependencies must gain
versions; publication order follows the dependency graph (`lagom-core` before `lagom-config`); and the
names must still be available. `cargo publish --dry-run` reports all of it without publishing.

**Falsifiable:** a claim that Hylla is crates.io-publishable while any git dependency remains in its
manifest; a claim that public repos alone make a Rust crate installable from the registry.

## RM38 · A DECLARED, USER-TRIGGERED STALENESS CHECK FOR PROJECTS USING GDD (dev-ruled 2026-09-10)

**What:** Hylla grows the ability to check that a project's pinned things — dependencies, CI action
versions, toolchains — are current, and to surface what has rotted. **It is a CHECK that reports, never
an updater that acts.**

**WHO IT IS FOR, and this is the boundary:** projects using GDD. Hylla already knows a GDD project's
manifests as graph nodes, so the staleness question is answerable from material it holds. A project
that only ingests for search gets nothing here and needs nothing.

**FULLY DECLARED, per HYLLA §1's first rule — and every word of this is the user's choice, not ours:**
whether it triggers AT ALL, on what event (a GDD session opening, a commit, a schedule, a manual call),
what it treats as stale, and what it does with the answer. **Hylla compiles NO policy about what
"current" means for someone else's project.** Our own 72h-and-no-older rule is OUR declaration for
THIS repo; it ships as an editable default definition, never as behaviour a user cannot replace.

**WHY IT IS ROADMAP AND NOT MVP:** it needs the declaration substrate (open registries, definition
loading, the event primitives DL-311 assigns to the engine) to exist first. Building it before those
land would mean compiling in the very policy this entry exists to keep declarable.

**THE MOTIVATING OBSERVATION, kept because it generalises:** hosted CI reported *"Node.js 20 is
deprecated… being forced to run on Node.js 24"* as an ANNOTATION on a GREEN run. A passing build said
nothing was wrong while the platform was already overriding our pins. **Staleness is invisible to a
pass/fail gate by construction**, which is exactly why it wants a check of its own rather than another
tier in the gate.

**Falsifiable:** a staleness check that mutates a manifest rather than reporting; a compiled notion of
"current" a user cannot override by declaration; this shipping before the definition substrate exists.

## RM39 · DESKTOP SHELL DEFECTS FOUND BY DOGFOODING THE APP (dev-observed 2026-09-17)

Found within the first hour of running the app as the developer's daily terminal. None blocks
dogfooding; all are real and must not be lost.

1. **A terminal font name that matches nothing FAILS SILENTLY.** `src/lib/fonts.ts`
   `resolveFontFamily` quotes the user's family and appends a fallback chain, so an unmatched name
   renders the fallback with no signal. Measured: macOS registers `IosevkaTerm Nerd Font Mono`, the
   developer entered the abbreviation `IosevkaTerm NFM` that Ghostty accepts, and the app silently
   used JetBrains Mono — indistinguishable from the setting not saving. **Against NO SILENT
   anything:** the setting surface must report that a family did not resolve, and should offer the
   families actually installed.
2. **Copy plays the system error sound** on the copy shortcut, so a successful copy sounds like a
   failure.
3. **The sidebar is only a file browser plus source control.** It owes: TWO independent sidebars,
   each movable to either side.
4. **The sidebar opened on the bare orchestration root while the terminal was at `~`.** It followed
   later when the shell moved into the worktree. The initial root is derived from something other
   than the terminal's actual cwd, and the two must agree at first paint.
5. **Typing feels delayed and choppy, not native.** Observed running a Claude Code session in the
   app's terminal. Terax renders xterm through its WebGL addon, so the expectation is native-grade
   latency; the cause is unknown and may be ours (the fork's changes, the renderer pool, or an
   agent-detection filter on the PTY read path) or the host. **Owed: a research pass comparing our
   terminal input and render path against current upstream terax, plus a measured keystroke-to-paint
   latency on both**, before anyone changes code. Per HYLLA §2, check upstream first.
6. **The process macOS runs is named `terax`** (`Hylla.app/Contents/MacOS/terax`), so Activity
   Monitor, crash reports and any process inspection show their name, not ours. Belongs to the
   DL-344 rename sweep.

## RM40 · A PROJECTS SIDEBAR THAT LAUNCHES AND WATCHES ORCHESTRATORS (dev-ruled 2026-09-17)

**The shape the desktop app is aiming at, recorded now so the sidebar work is not designed twice.**
Built for Claude Code FIRST, as the harness we actually run.

1. **A PROJECTS list in the sidebar.** The user creates a project; it expands like a file tree into
   the ORCHESTRATORS and branches running under it, with live state.
2. **A META-ORCHESTRATOR LAUNCHES ORCHESTRATORS.** The user tells it to start work on a new branch;
   through MCP that mints the branch, opens a new terminal instance, and auto-launches an
   orchestrator there with its directive and pointers to the files and records it needs.
3. **ORCHESTRATORS TALK TO EACH OTHER THROUGH THE KANBAN, over MCP**, exactly as agents already talk
   to agents. No side channel, no private protocol — the board is the medium.
4. **WHY IT BELONGS TO THE PRODUCT, not to scripts:** this is the declared-workflow substrate doing
   its own job. A compiled notion of "project", "orchestrator" or "branch" would violate §1 the same
   way a compiled workflow does; each is a user declaration the engine enforces.

**Unblocked by:** the workflow engine's spawn path having a production caller (the harness is built
and unplugged), plus the MCP surface for branch and terminal creation.

## RM41 · HARVEST UPSTREAM TERAX FIXES WITHOUT LOSING OUR OVERRIDES (dev-ruled 2026-09-17)

`app/` forks terax v0.8.5. Upstream has moved, and some defects we are living with are likely fixed
there. **A research pass compares upstream's current tree against our fork and reports, per change,
what it fixes and whether it collides with a Hylla override** — branding, data-dir resolution, the
Hylla graph and kanban surfaces, capability wiring. **Adoption is SELECTIVE and per-change; a blanket
merge would silently revert our own work**, which is the entire risk this entry exists to name.

## RM42 · THE TRUST-WEIGHTED CONNECTION ALGORITHM (dev-ruled 2026-09-22, DL-360 item 4)

**Roadmap because it is unsolved — and it may NOT be forgotten.** Concept agents find connections
generously, including the obvious ones, then weight them down and up, over and over, by LLMs and by
people. **A connection that was ever found is never weighted to zero.**

What the algorithm must answer:
- **Disputed as data.** A built-in field such as "disputed", carrying a weight derived from the trust
  of whoever disputed it.
- **Trust of a reviewer.** How to score an accredited user, the public, a paper's reviewer from forty
  years ago, and an LLM — by which model and which speciality — in proportion to each other.
- **Accreditation.** How users and papers become accredited, and by whom.
- **Reinforcement and use.** "Repeated paths need weights (like neurons)"; weight should go "down with
  use, reevaulation, and more so with accredited humans", and up as well. Which signals raise or lower
  weight, and on which axis, is part of the algorithm.
- **Its axis.** Separate from `veracity` (external DOI-keyed fact only, SPEC INV-117/118) and from
  `activation`; how it enters the rerank blend is open.

Prior art to read first: Swanson's ABC model (1986); Swanson & Smalheiser 1996; Preiss & Stevenson
2017; Calude & Longo 2017 (agent-identified as the diminishing-returns paper, not yet confirmed by the
developer). Related entries: RM28, RM29, EG1. MVP starts the mechanism configurable and never hardcoded
(DL-360).
