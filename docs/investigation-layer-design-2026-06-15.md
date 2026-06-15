# Hylla Investigation Layer — Design Notes (2026-06-15)

> **Status: PROPOSED / under discussion.** Captures the research + conclusions from the
> 2026-06-15 design session so they survive compaction + container rebuild. The NAME
> ("skill" → ?) and several forks below are NOT yet decided — see "Open decisions".
> Grounded in 4 parallel research agents (polyglot, vuln model, skill-model, naming);
> citations in the session transcript. SUPERSEDES nothing yet; informs the LEFT-TO-DO tail.

## 1. The anchor: your vision is already the spec (§1.1.20)

SPEC §1.1.20 (dev decision 2026-06-04): **"Hylla is a deterministic skill/primitive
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
- Class A: `{findings[] (SARIF-shaped, each with reasons[]), graph_group, suggested_next[]}`
- Class B: `{question, context_items[] (node-ref + evidence, token-budgeted), graph_group,
  suggested_next[]}` — **a minimal context bundle + a Question, NEVER a verdict.**

The "pi agent harness" idea = tier 2. Hylla stays tier 1: it hands the agent a navigable
reference-network + deterministic findings; the agent does the thinking.

## 2. §6.13 model (spec) vs build

- A recipe = named, declarative, **deterministic** composition of scoped graph reads +
  §6.12 checks into ONE callable surface with a token budget + a class (A deterministic /
  B semantic) + optional auto-fire triggers. Authored as files under `.hylla/skills/`.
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

**Built (as of 789f618):** skill engine real (Recipe/RecipeSet/RecipeClass, Validate, Run);
internal/check Pipeline → SARIF real; `hylla_skill_run/list` live + scope-gated; Class-A
checks now RUN over MCP via parser-backed Scope.Files + `lang.NewGoAnalyzer()`; GoAnalyzer
has missing-package-doc + (new) blank-import + missing-decl-doc; `serve.go` wires WithParser.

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

## 5. The name (skill → ?) — DECISION PENDING

The internal data model already uses `Recipe`/`RecipeSet`/`RecipeClass`, so "skill" is only
the top-level NOUN + package name + MCP wire names + config path — the rename maps cleanly
onto the existing Recipe layer (type names need not change).

"skill" spans: `internal/skill/`, `internal/mcp/skills.go`, MCP tool strings
**`hylla_skill_run`/`hylla_skill_list`** (most sensitive external surface), `SkillResult`,
`.hylla/skills/` config path, `[skills]` TOML, `mcp.WithSkills`, SPEC §6.13/§1.1.20,
CLAUDE.md/STATUS/HANDOFF. **Rename is STAGED, never a blind `rg` replace.**

Ranked candidates:
1. **uppslag** (Swedish: a reference-work entry/lookup — headword + definition + cross-refs +
   context bundle; literally what a tier-1 pull returns). Reinforces hylla=shelf at the
   lexical level. Zero collisions in the repo. Downside: opaque to English speakers (irrelevant
   in a CLI/MCP proper-noun context).
2. **shelfmark** (English; a Dewey call-number — the address that locates + classifies a
   resource on a shelf; maps onto scope + class + recipe name). Zero collisions.
3. **atlas** (navigable map over connected territory). Zero collisions; slightly grandiose.

Staged migration: (1) internal pkg rename [no external breakage] → (2) MCP wire names
[BREAKING — gate behind semver/deprecation alias if any client is wired] → (3) config path
(`.hylla/skills/` → ? or keep as stable alias) → (4) SPEC + docs → (5) Go options.

## 6. Concrete build deltas (the new LEFT-TO-DO, in rough priority)

1. **Neighborhood scope-key + `suggested_next` projection** — turn the flat single-key scope
   into a start-from-symbol bounded multi-hop pull across all kinds; compose `hylla_neighbors`
   into recipes; add the deterministic `suggested_next` projection (high-fan-in / unenriched /
   version-mismatched / CVE-flagged neighbors). This makes tier-1 a "connected group."
2. **Dep/config/CI/Docker nodes (§6.7 Pass-1)** — DepManifestParser + Module nodes +
   DECLARES/RESOLVES_TO/DECLARES_TOOL edges; GH-Actions/Dockerfile/Makefile/lockfile adapters.
3. **Ingest commodity scanners as SARIF edge-sources** (OSV-Scanner, govulncheck, zizmor,
   hadolint, Trivy) rather than reimplement.
4. **Cross-surface drift checks** (the 3 lead demos) as Class-A recipes.
5. **Polyglot adapter work**: fix CSS false-positive + TS arrow-const; add config-surface
   walkers; add bage grammars for PHP/Swift/Kotlin (upstream bage work).
6. Fix `ports.Decl.Kind` Godoc (raw tree-sitter vs canonical).

## 7. Open decisions (forks for the dev)

- **The name** (uppslag / shelfmark / atlas / keep "skill").
- **Vuln strategy:** ingest commodity scanners as SARIF sources (recommended) vs reimplement
  natively vs hybrid.
- **Polyglot priority:** proven-generic top langs + vuln config surfaces first, vs add
  PHP/Swift/Kotlin grammars first, vs config-surfaces-first.
- **`suggested_next` ownership:** Hylla-deterministic projection (recommended) vs agent-derived.
- **MCP wire-name breakage tolerance** (are external clients already wired to `hylla_skill_*`).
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
3. Neighborhood scope-key + `suggested_next`; dep/config/CI/Docker nodes; ingest scanners as SARIF;
   cross-surface drift checks (the vuln JOIN).
4. The `skill`→`debrief` staged rename.
5. Polyglot config-surface adapters + PHP/Swift/Kotlin grammars; CSS/TS fixes.
