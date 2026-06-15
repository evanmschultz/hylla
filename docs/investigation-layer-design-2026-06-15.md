# Hylla Investigation Layer — Design Notes (2026-06-15)

> **Status: research notes + DECIDED rulings (2026-06-15); rename + drift-JOIN reconciliation complete.** §§5, 9, 10 record the dev's
> DECISIONS — name = `debrief`/`debriefs` (**rename now complete in code + docs**); Q1 = LLM-judged analogy; Q2 = global concept node
> per slug; vuln = SARIF-ingest JOIN (**manifest-vs-lock drift JOIN shipped**); killer feature + enforcement tool pair. These are
> reflected in CLAUDE.md / AGENTS.md / SPEC.md / README.md (reconciled 2026-06-15, updated 2026-06-15). §§1-4, 6
> remain research/architecture context. Grounded in parallel research agents; survives
> compaction + container rebuild. Only the forks left in §7 are still open.

## 1. The anchor: your vision is already the spec (§1.1.20)

SPEC §1.1.20 (dev decision 2026-06-04): **"Hylla is a deterministic debrief/primitive
provider, NOT an agent harness."** Hylla exposes deterministic, token-free primitives over
MCP and NEVER embeds an agent or renders an LLM verdict. This IS the two-tier seam:

- **TIER 1 — "auto" (Hylla, deterministic, token-free, no LLM).** A single command takes an
  entry query (a start symbol / concept / file / dep / config node) and deterministically:
  (a) gathers a CONNECTED graph neighborhood via bounded multi-hop traversal across ALL node
  kinds (code.* + doc.* + concept.* + dep/Module + config/CI/Docker — NOT just one file's
  extension); (b) runs the recipe's §6.12 checks over the in-scope files; (c) returns
  `{findings[], graph_group{nodes,edges}, suggested_next[]}`. Explainable by construction.
- **TIER 2 — "fluid" (the consuming ORCH/agent harness: Claude Code, Tillsyn, a shell).**
  Investigations that need agent reasoning + outside-repo lookups (CVE search across packages,
  supply-chain triage, "does this recipe REALLY do what the deps imply"). Hylla owns NONE of
  this. The harness COMPOSES tier-1 auto-pulls: run a recipe → get group + suggested_next +
  deterministic findings → walk the suggested edges with more tier-1 calls → layer live CVE
  feeds + LLM judgment the harness owns.

**The seam (MCP surface Hylla exposes):** `hylla_<recipe>_run(artifact, branch, recipe[,
start_node])` →
- Class A: `{findings[] (SARIF-shaped, each with reasons[]), graph_group, suggested_next[], unknowns[]}`
- Class B: `{question, context_items[] (node-ref + evidence, token-budgeted), graph_group,
  suggested_next[], unknowns[]}` — **a minimal context bundle + a Question, NEVER a verdict.**

The "pi agent harness" idea = tier 2. Hylla stays tier 1: it hands the agent a navigable
reference-network + deterministic findings; the agent does the thinking.

## 2. §6.13 model (spec) vs build

- A recipe = named, declarative, **deterministic** composition of scoped graph reads +
  §6.12 checks into ONE callable surface with a token budget + a class (A deterministic /
  B semantic) + optional auto-fire triggers. Authored as files under `.hylla/debriefs/` (formerly `.hylla/skills/`).
- **Class A** = fully deterministic (graph queries + static analysis): dead-code,
  leak-pairing, source→sink, complexity/topology, wrapped govulncheck CVEs → returns the
  finding directly, no LLM.
- **Class B** = returns the minimal sufficient context bundle + a Question; the harness's
  model renders the verdict.
- **Context-budget contract** (§6.13) is the anti-overload mechanism: progressive disclosure
  (summary → node-refs → full content only on drill), server-side scope-gate (§1.1.16),
  bounded/depth-limited traversal. A recipe returns the minimal sufficient bundle, never a dump.
- §6.12 checks are modeled on Go's `go/analysis` Analyzer (composable `Requires`); findings
  serialize as **SARIF 2.1.0 — the SAME contract used to ingest EXTERNAL tools' findings back
  onto graph nodes.** (This is the load-bearing fact for the vuln strategy below.)

**Built (as of 789f618 + subsequent rename drop):** skill engine real (Recipe/RecipeSet/RecipeClass, Validate, Run);
internal/check Pipeline → SARIF real; `hylla_debrief_run` / `hylla_debrief_list` live + scope-gated
(old `hylla_skill_run` / `hylla_skill_list` remain as deprecated aliases, same handlers); Class-A
checks now RUN over MCP via parser-backed Scope.Files + `lang.NewGoAnalyzer()`; GoAnalyzer
has missing-package-doc + (new) blank-import + missing-decl-doc; `serve.go` wires `WithParser` + `WithDriftChecker`. (The §6.13 debrief recipe tools register via the separate `WithDebriefs` option — with `WithSkills` as its deprecated alias — but are NOT yet wired into the production `serve` path, pending a recipe-loading source: the tool definitions + alias gate exist, the production registration does not.) Also built: dep.Module nodes from go.mod/go.sum ingest; `ports.DriftChecker.DepDrift` + DGraph adapter; `hylla_vuln_drift` MCP tool; `App.DriftForArtifact` Wails binding; `DriftPanel` FE component (collapsible, shows DriftVersionMismatch / DriftMissingLock / DriftOrphanLock per artifact+branch).

**Gaps for tier-1 "connected investigation group":**
1. Scope query is FLAT + SINGLE-KEY ("artifact" = whole-artifact node dump). NO
   neighborhood / start-from-symbol scope key.
2. `hylla_neighbors` (one-hop graph-nav) EXISTS but is NOT composed into recipes.
3. `suggested_next` (the navigable "investigate these" projection) does not exist.
4. Dep-manifest / config / CI / Docker nodes are SPEC-only (§6.7 Pass-1 DepManifestParser) —
   not built. Without them, neighborhoods can't cross into the vuln-relevant surfaces.

## 3. Polyglot reality (honest coverage)

bage v0.4.0 = **20 grammar-backed languages + 1 grammar-free `LangText` fallback** (the
"21 languages" claim was off by one). Generic extraction = pure SUBSTRING matching on
tree-sitter node-kind strings (`isDeclKind`) — grammar-table-free by design.

| Surface | Grammar? | Generic decl extraction | What Hylla needs |
|---|---|---|---|
| Go | yes | PROVEN (receiver-type hand-coded) | nothing |
| Rust | yes | PROVEN (best — all `*_item`) | nothing |
| C#, Java, Ruby | yes | WORKS (class/method/iface/enum) | nothing (annotations invisible) |
| Python | yes | WORKS | decorators / `__all__` missed |
| TS/TSX/JS | yes | WORKS but arrow-`const` labeled `Block` not `Function` | fix `kindForDecl` |
| C / C++ | yes | PARTIAL: func yes; `struct_specifier`/`class_specifier`/preproc NO | C-specific heuristic |
| Bash | yes | PARTIAL: only `function_definition` | var/source/export walk |
| **PHP, Swift, Kotlin, Scala, Lua, Elixir, Dart** | **NO** | **absent → LangText line fallback** | **bage grammar bindings** |
| CSS | yes | **SPURIOUS**: CSS `declaration` (property:value) matches `isDeclKind` → 100s of junk nodes | exclude CSS from Outline-decl ingest |
| YAML, TOML, JSON, XML, Makefile, Markdown | yes | **ZERO Outline symbols** (node kinds don't match decl heuristic) | per-surface CST walker |
| Dockerfile, Justfile, .gitignore, go.sum, lockfiles, .env | NO | LangText line fallback | line-scan adapters |

**Conclusion:** "truly polyglot + beyond-code for vulns" is NOT automatic from bage. It needs:
(a) **bage grammar bindings** for PHP/Swift/Kotlin (PHP is on the priority list and is
absent today); (b) **per-surface adapter walkers/line-scanners** in Hylla's lang-adapter
layer for the vuln-relevant config surfaces (GH-Actions YAML, Dockerfile, Makefile,
lockfiles) — these have grammars or text fallback but currently yield ZERO structured nodes;
(c) two real bug fixes: CSS false-positive, TS arrow-const mislabel. None of (b) needs new
grammars — bage's raw CST is reachable via `OpenFile`/`ParserPort`.

Also note: `ports.Decl.Kind` Godoc claims canonical vocab ("function") but the adapter
actually emits RAW tree-sitter strings ("function_declaration"). Production is correct; the
Godoc lies — fix the doc (or add a canonical mapping). This is the polyglot-normalization seam.

## 4. Beyond-code vulnerabilities — the JOIN is the differentiator

**Single-surface scanners are commodities; INGEST them, don't reimplement.** OSV-Scanner,
govulncheck, zizmor (GH-Actions), hadolint (Docker), Trivy/Grype (SBOM) each emit SARIF →
ingest as edge/node sources onto the graph (the §6.12 SARIF contract already supports this).
Hylla's unique value = **cross-surface predicates no single tool catches.**

**Graph node/edge model (to build, §6.7-aligned):**
- Nodes: `Dependency(ecosystem,name,version,PURL)`, `Advisory/CVE(id,affected-range,fixed-in)`,
  `ManifestEntry(file,declared-version)`, `LockEntry(file,resolved-version)`,
  `ToolVersion(tool,version,surface)`, `Action(owner/repo)`, `Ref(tag|branch|SHA,is_immutable)`,
  `DockerImage(name,tag,digest)`, plus code `Symbol` for reachability.
- Edges: `DECLARES`, `RESOLVES_TO`, `HAS_ADVISORY` (OSV-keyed → interoperates with feeds),
  `DECLARES_TOOL`, `USES_ACTION`, `REACHES` (call-graph reachability).
- Model **"drift" as a first-class edge/check**: a Dependency/ToolVersion node referenced
  from N surfaces with disagreeing versions IS the core primitive. "Pinned" ≡ SHA-immutable,
  not "has a version" (the tj-actions incident: tag-mutability is load-bearing).

**Three lead demos — cross-surface vulns NO single tool catches:**
1. **Reinstalled-CVE:** manifest says lib@1.2 (patched) but Dockerfile/CI `npm install`
   (not `npm ci`) honors a stale lockfile pinning lib@1.1 (CVE). Manifest scanners see safe;
   the shipped image is vulnerable. (DECLARES vs RESOLVES_TO mismatch + Docker install-cmd.)
2. **Tool-version drift:** Go version declared in 4 places (.mise.toml, go.mod×N, CI) with no
   cross-check (Pulumi #22736; Dependabot gomod↔Dockerfile blind spot). (DECLARES_TOOL disagree.)
3. **Unpinned-action + secret 2-hop path:** a floating GH-Action ref (`is_immutable=false`)
   on a job with secret access (tj-actions class). (USES_ACTION → Ref(not SHA) + secret edge.)

**Auto vs fluid split:**
- AUTO (deterministic graph predicates, tier 1): is every GH-Action SHA-pinned; do
  DECLARES vs RESOLVES_TO versions match; do DECLARES_TOOL edges agree across surfaces;
  HAS_ADVISORY edge present; latest-tag / root-USER Dockerfile; **reachability (govulncheck-
  style call-graph) STAYS auto — static + deterministic even though it feels deep.**
- FLUID (LLM judgment, tier 2): postinstall-script intent, typosquat/confusion likelihood,
  live-CVE applicability at investigation time, build-backdoor triage.

## 5. The name — COMPLETE: debrief / debriefs (rename landed)

The rename is done. The internal data model uses `Recipe`/`RecipeSet`/`RecipeClass` (unchanged).
User-facing surfaces are now:

- **Package:** `internal/debrief` (was `internal/skill`).
- **Result type:** `DebriefResult` (was `SkillResult`).
- **MCP wire tools:** `hylla_debrief_run` / `hylla_debrief_list` (primary). `hylla_skill_run` / `hylla_skill_list` remain as **deprecated aliases** behind an alias gate in `internal/mcp/server.go` — same handlers, description text flags deprecation.
- **Config dir:** `.hylla/debriefs/` (was `.hylla/skills/`). `[debriefs]` TOML section (was `[skills]`).
- **Go option:** `mcp.WithDebriefs` (primary). `mcp.WithSkills` is a deprecated alias that delegates to `WithDebriefs`.
- **SPEC + docs:** §6.13 / §1.1.20 / §2.1 updated (this reconciliation pass).

The three name candidates (uppslag, shelfmark, atlas) evaluated in earlier drafts were superseded by the dev's ruling: **debrief**.

## 6. Concrete build deltas (LEFT-TO-DO, in rough priority)

**Shipped since this doc was first authored:**
- dep.Module nodes from go.mod/go.sum ingest (manifest + lock surfaces).
- `ports.DriftChecker.DepDrift` + DGraph adapter (DriftVersionMismatch / DriftMissingLock / DriftOrphanLock).
- `hylla_vuln_drift` MCP tool + `App.DriftForArtifact` Wails binding + `DriftPanel` FE component.
- `hylla_debrief_run` / `hylla_debrief_list` MCP tools; `hylla_skill_*` deprecated-alias gate.

**Remaining:**

1. **Neighborhood scope-key + `suggested_next` projection** — turn the flat single-key scope
   into a start-from-symbol bounded multi-hop pull across all kinds; compose `hylla_neighbors`
   into recipes; add the deterministic `suggested_next` projection (high-fan-in / unenriched /
   version-mismatched / CVE-flagged neighbors). This makes tier-1 a "connected group."
2. **Remaining dep/config/CI/Docker nodes (§6.7 Pass-1)** — DECLARES/RESOLVES_TO/DECLARES_TOOL
   edges beyond go.mod/go.sum; GH-Actions/Dockerfile/Makefile/lockfile adapters (YAML/TOML CST
   walkers needed — these yield ZERO structured nodes from bage today).
3. **Ingest commodity scanners as SARIF edge-sources** (OSV-Scanner, govulncheck, zizmor,
   hadolint, Trivy) rather than reimplement.
4. **Broader cross-surface drift checks** (the 3 lead demos: Reinstalled-CVE, Tool-version drift,
   Unpinned-action + secret 2-hop path) as Class-A debrief recipes. The manifest-vs-lock
   dependency drift check is shipped; the Docker/CI/Action surfaces are still ahead.
5. **Polyglot adapter work**: fix CSS false-positive + TS arrow-const; add config-surface
   walkers; add bage grammars for PHP/Swift/Kotlin (upstream bage work).
6. Fix `ports.Decl.Kind` Godoc (raw tree-sitter vs canonical).

## 7. Open decisions

**RESOLVED 2026-06-15** (see §§9–10): the name = `debrief`/`debriefs`; Q1 concept matching =
LLM-judged analogy; Q2 concept identity = global node per slug; vuln strategy = ingest
commodity scanners as SARIF + native cross-surface JOIN; polyglot priority = config/vuln
surfaces first.

**STILL OPEN (forks for the dev):**
- **`suggested_next` ownership:** Hylla-deterministic projection (recommended) vs agent-derived.
- **MCP wire-name breakage tolerance** — resolved: `hylla_skill_*` are now deprecated aliases (same handlers, alias gate ships), so external clients wired to the old names continue to work. No forced migration. Migrate when ready.
- **Reachability scope** (govulncheck-style call-graph edge vs version-keyed only).

## 8. Persistence (so the ultracode loop doesn't forget)

This doc is the durable anchor (committed → survives compaction + container rebuild). Memory
notes carry the one-liners: [[hylla-deterministic-provider-not-harness]],
[[hylla-vuln-join-differentiator]], [[bage-polyglot-reality]], [[no-mocks-real-testcontainers-only]],
[[hylla-concept-groups-killer-feature]]. ULTRACODE_STATUS.md LEFT-TO-DO points here.

## 9. 2026-06-15 dev redirect (DECISIONS + reprioritization)

- **NAME DECIDED: `debrief` (singular) / `debriefs` (plural)** — supersedes §5's "pending". Reserve
  "skill" for the agent-harness layer. Staged rename per §5 migration plan. README goal section
  written around debriefs-vs-skills (committed).
- **PRIORITY #1 = cross-domain concept groups across DISPARATE sources** (e.g. a biology paper and a
  knot-theory/topology math paper getting an edge via a shared deep idea). This is the north star and
  comes BEFORE polyglot breadth / vuln depth. "Get it working now, refine prompts + summaries later,
  in the open with the community."
- **Hierarchical-summary ENFORCEMENT (core mechanism under concept groups):** Hylla builds the
  structural graph AND decides how nodes get hierarchical summaries, bottom-up. Hylla ENFORCES that
  (a) every child's summary exists BEFORE a parent is summarized, and (b) a parent summary is GROUNDED
  IN ALL of its children — even when an external agent drives summarization over MCP (Hylla supplies
  the child summaries as mandatory context and refuses/orders-first if children are unsummarized). The
  existing bottom-up dep-ordered ready-queue scheduler is the base; the enforcement + grounding
  contract is the delta. This grounded layering is what makes concept groups trustworthy.
- **LLM in tests:** minimal now. NO in-memory fake model. Where an LLM is needed → **Ollama local +
  Claude Haiku** (real, cheap), opt-in. Recorded-real responses as fixtures allowed but not the
  headline. Summaries "caveman-simple" from the start; refine later.
- **Prompt-injection resistance:** build the SYSTEM + document the GOAL + open questions (README/docs),
  but DO NOT block shipping the core on it. Down the road.
- **Open questions for the community (now in README):** prompt-injection resistance, re-examination
  (when/how to re-summarize/re-group), human-in-the-loop, cross-domain concept-edge quality, beyond-code
  vuln coverage.

### Reprioritized build order (post-redirect)
1. **De-fake the test suite** (real DGraph testcontainers + real fixture repos/papers + table-driven;
   Ollama/Haiku for the LLM seam) — [[no-mocks-real-testcontainers-only]]. Land item 3 first (done).
2. **Hierarchical-summary enforcement** + **cross-domain concept groups across real papers** (the
   killer feature) — real paper fixtures, grounded bottom-up summaries, cross-paper concept edges.
3. Neighborhood scope-key + `suggested_next`; remaining dep/config/CI/Docker nodes; ingest scanners as SARIF;
   broader cross-surface drift checks (manifest-vs-lock drift shipped; Docker/CI/Action surfaces still ahead).
4. ~~The `skill`→`debrief` staged rename.~~ **DONE** — `hylla_debrief_*` tools shipped; `hylla_skill_*` deprecated aliases in place; `.hylla/debriefs/` config dir; `DebriefResult` type; docs reconciled.
5. Polyglot config-surface adapters + PHP/Swift/Kotlin grammars; CSS/TS fixes.

## 10. Killer-feature design decisions (DECIDED 2026-06-15)

Grounding (KG1–KG4) + dev rulings. The killer feature = cross-domain concept groups linking
DISPARATE sources. Decisions:

- **Q1 — concept matching = LLM-JUDGED ANALOGY now.** Disparate-domain papers use different
  WORDS for the same deep idea, so exact slug-match is nearly useless for the killer feature.
  Detect "same deep idea" via the existing LLM seam (Ollama/Haiku judges analogy) — NO embeddings
  infra required to start. (Embeddings = later scale-up.)
- **Q2 — concept identity = GLOBAL concept node per slug.** ONE physical concept node in a
  corpus-level scope (a reserved corpus ArtifactRef), referenced by all artifacts that express it.
  Gives concept aliases / external-refs / parent-concepts a home + clean cross-artifact edges.
  **This supersedes the SPEC §4.10/§1.1.18 "per-artifact rows joined by slug at query time" reading**
  — slug stays the identity key, but there is ONE physical node, not N. (SPEC must be updated to match.)
- **Hierarchical-summary enforcement (build):** (A) harden the Hylla-driven cascade with a
  child-COMPLETENESS gate (parent refuses to summarize unless every CONTAINMENT child has a
  non-empty summary) + a "ground in every child" prompt directive; (B) build the external-agent
  path = a read+write MCP tool PAIR — `hylla_enrichment_context` (supplies all child summaries as
  mandatory context) + `hylla_submit_summary` (refuses if any containment child is unsummarized,
  orders-them-first). Enforcement scopes to CONTAINMENT edges.
- **Real-LLM tests:** new `//go:build integration` files exercising real `Enrich` + `ExtractConcepts`
  via fantasy `openaicompat`(Ollama) + `anthropic`(Haiku), env-guarded to skip cleanly. VERIFY the
  latest stable Haiku model ID + transitive deps (anthropic/openai-go in go.sum) before writing — no assumptions.

### Known doc contradictions to reconcile (this is what the reconciliation pass fixes)
- CLAUDE.md "mocks ONLY for thin pass-through service units" ⟂ [[no-mocks-real-testcontainers-only]].
- CLAUDE.md body = full cascade methodology ⟂ the LEAN+Workflow banner (cascade is historical).
- SPEC §4.10/§1.1.18 per-artifact slug-join ⟂ Q2 global-concept-node.
- "21 languages" ⟂ reality (20 grammars + text fallback).
- "skill" everywhere ⟂ debrief decision (staged rename; docs note the decision now).

## 11. LLM layer + lossless multimodal ingestion (DECIDED 2026-06-15)

### 11.1 LLM-layer decisions

Hylla owns its LLM seam via two minimal ports:

```
ports.ChatModel  { Generate(ctx context.Context, prompt string) (string, error) }
ports.Embedder   { Embed(ctx context.Context, inputs []string) ([][]float64, error) }
```

**charm.land/fantasy is DROPPED.** Every consumer used only single-shot `Generate`; the
fork + its 7-method interface were ceremony with no consumer benefit.

**Adapters (both implement the ports above):**

- **MCP-sampling adapter** — implements `ChatModel`. Token-free; delegates generation to the
  CONSUMER's own model via the MCP sampling protocol. This is the **production default**: Hylla
  calls no provider directly and incurs no token cost.
- **Minimal stdlib OpenAI-compatible client** — implements both `ChatModel` and `Embedder`.
  Works with ANY `/v1`-compatible endpoint (Ollama, OpenAI, vLLM, LM Studio) by supplying
  `base_url + api_key + model`. Used in integration tests (Ollama/Haiku) and as the
  self-hosted fallback.

**Multimodal seam:** `NodeContext` gains an optional `PageImages []BlobRef` field (nil at
construction today). When a consumer passes page images, a multimodal model can receive them
as image content blocks — no interface change required then or now. The seam is additive.

**Why:** the consuming harness (Claude Code, Tillsyn, a shell) already owns a capable model;
forcing Hylla to manage provider credentials and token spend for every enrichment call was
redundant coupling. MCP sampling is the architecturally correct production path; the
OpenAI-compat client covers self-hosted / offline / test scenarios.

### 11.2 Lossless + multimodal three-layer ingestion architecture

Losslessness comes from a firm rule: the source is NEVER discarded.

**Layer 0 — original bytes (the source of truth).** The raw document bytes are hashed
(SHA-256) and stored verbatim. Nothing about the original is derived or inferred at this
layer.

**Layer 1 — page images (visually lossless + multimodal by construction).** Every page is
rendered to an image. This captures equations, figures, tables, two-column layout, and
anything a text extractor would silently drop. Page images are multimodal by construction:
they can be handed to a vision model as content blocks (via MCP sampling, token-free) without
any additional extraction step.

**Layer 2 — structured/markdown extraction (a cheap, additive, possibly-lossy navigation
layer).** Best-effort structured or markdown text, produced by a sidecar tool. This layer is
DERIVED and NEVER replaces the source. Its role is fast, cheap navigation — not ground truth.

**Binary storage — content-addressed BlobStore.** Original bytes and page images live at
`.hylla/blobs/<sha256>`. Graph nodes hold a `{hash, content-type, byte-length}` reference
triple — **bytes are never stored in DGraph** (the rejected-JSON-blob rule is absolute).

**Node model:**

```
doc.Doc     (raw blob ref; Position==nil for non-byte-addressable formats)
  └─ doc.Page   (page-image blob ref + extracted page text)
       └─ doc.Section / doc.Paragraph / doc.Image / doc.Figure / doc.Table
```

**Tooling (all swappable behind `ports.DocLoader`):**

- **go-pdfium** (MIT, Go-native, no GPU) — page rendering to images.
- **MinerU** (Apache) or **Docling** (MIT) sidecar — structured extraction; MinerU is
  preferred for math/LaTeX, Docling for tables.
- **EPUB** — keep the `.epub` zip as the Layer 0 blob; extract XHTML + images directly (no
  OCR required).

MCP sampling carries image content blocks natively, so a multimodal consumer model can be
handed a page image without Hylla touching the model API at all.

### 11.3 Ingest-expensive / consume-cheap philosophy

**Ingestion is where you spend.** It is lossless, may be computationally expensive, and is
multimodal. The original bytes, page images, and structured extraction are captured ONCE with
whatever tooling (and model tier) the content demands. After that the lossless graph is
CHEAP to consume:

- Cheaper models summarize, traverse, and sharpen concept edges.
- Cross-artifact concept connections surface via the graph structure.
- The MCP surface increasingly lets the CONSUMER's own model do the reasoning, token-free.

**DEFAULT MODEL TIERING (a BELIEF + the hylla-org default — NOT enforced; anyone may use
any model):**

1. **Cheap models do the initial hierarchical summaries.** Each node's summary prompt
   contains only that node's own content plus its children's already-completed summaries —
   the enforced bottom-up grounding ensures the cheap model never needs to reason across the
   whole corpus at once. Cheap models handle this well.
2. **A mid-level model creates concept nodes.** Per-artifact concept-group extraction (which
   symbols / ideas constitute a coherent concept in this artifact) and the cross-artifact
   concept nodes + edges (which concepts across sources express the same deep idea) require
   more semantic judgment than plain summarization; a mid-tier model earns its cost here.
3. **Concept connections are cross-checked with vector-similarity search over 5–10 variants.**
   Running multiple phrasings of the same concept through similarity search catches
   cross-artifact links a single cheap pass might miss. The lossless graph makes re-running
   this check cheap — nothing needs to be re-ingested.

Hylla does NOT enforce which model does what. This is the default the hylla-org uses for its
own ingestion and the rule we recommend as a starting point. We state it explicitly as a
BELIEF and we actively welcome and encourage community discussion and input on solving the
cost/quality tiering problem optimally — this is one of the open questions in the README.

**Limitations (stated honestly):**

- Multimodal and lossless capture MUST happen at ingest time. You cannot cheaply reconstruct
  what was not captured; a text-only ingest of a figure-heavy PDF is permanently lossy.
- Cheap models can drive text/code graph-directed edits (GDD) in a limited realm, but NOT
  where Playwright, visual inspection, or runtime verification is required. Those paths still
  need capable models and human review gates.
