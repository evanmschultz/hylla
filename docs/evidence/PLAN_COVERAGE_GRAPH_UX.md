# Plan coverage — graph/kanban UX, agent identity, escalation, evidence, plugins

Read-only survey of `docs/MVP_DECISIONS_LOG.md`, `docs/MVP_EXECUTION_PLAN.md`,
`docs/PLATFORM_VISION.md`, `SPEC.md`, `docs/HANDOFF.md`, `docs/DEFERRED.md`, `HYLLA.md`.
DL entries resolved by NUMBER (log is append-only; highest number wins).
Line numbers are hints to re-derive.

| # | Intention | Verdict |
|---|---|---|
| 1 | Kanban view, columns as open registry | **PLANNED** |
| 2 | Graph mode from a node → blockers/followers → back | **PARTIAL** |
| 3 | Kanban card IS a graph node; work/runs/records/evidence as graph nodes+edges | **ABSENT — and contradicted** |
| 4 | File and diff views in the UI | **ABSENT** |
| 5 | Agent identity; dropdown to tag agent/branch/project; workflows owned by an orchestrator | **PARTIAL** |
| 6 | Escalation chain agent → owning orch → meta-orch → user | **PARTIAL** |
| 7 | Evidence as a field/edge on the node | **ABSENT** |
| 8 | Non-agent command step in workflows | **PLANNED as a REQUIREMENT; design is an OPEN FORK** |
| 9 | Two-way live text sync phone↔desktop; secure remote link failing closed | **ABSENT** |
| 10 | Plugin system; core graph and GDD never plugin-reachable | **PARTIAL (roadmap only)** |

---

## 1. Kanban view, columns as an open registry — PLANNED

The board itself is a shipped FE unit, and the column registry is a ratified conversion owned by
cascade 44.

`docs/MVP_DECISIONS_LOG.md:856-859` (DL-42):
> - **FE5**: own kanban.html entry (graph.html idiom); ~1s cursor poll (SSE/WS deferred);
>   client-side run derivation at MVP scale; kanban size budget 250 KB gzip; e2e seed = ONE
>   globalSetup seeder (parallel-project EventId collision fix); tauri transport gained
>   poller timeout (falsifier-caught wedge).

Open registry — `docs/MVP_DECISIONS_LOG.md:12751-12755` (DL-312, the highest-numbered ruling on
closure):
> **WHAT IS SUPERSEDED:** that the event taxonomy, the kanban column set, and the MAST failure-mode set
> are CLOSED compiled enums. Closure is the violation. Fail-loud remains RIGHT and moves to where it
> belongs: **an event name, column or failure mode absent from the DECLARATION is refused loudly** —
> which is stronger than a compiled list, because it also refuses names a compiled list never
> anticipated.

Seed data survives — `docs/MVP_DECISIONS_LOG.md:12757-12759`:
> **WHAT SURVIVES INTACT — this is a repeal of CLOSURE, never of CONTENT.** The 20 event names, the
> eight columns, and the 14 MAST modes verified from arXiv 2503.13657v3 remain exactly as researched
> and become **the DEFAULT DEFINITION's seed data**, shipped as downloadable user-editable rows.

Restated normatively at `HYLLA.md:243-246`, and owned by a live cascade —
`docs/HANDOFF.md:277-279`:
> - **`44-hardcode-conformance` (`HC`)** — close the HYLLA §1 violations: composites (declared results,
>   DL-326), the MAST taxonomy, hook kinds, events, kanban columns as user-editable DEFINITIONS. Seal
>   held until cascade 46 merges.

Also ruled MVP-required: the board talks two-way to running agents, deferred past first dogfood —
`docs/MVP_DECISIONS_LOG.md:11872-11876` (DL-295), indexed as `docs/DEFERRED.md:1171-1196` (AF58).

## 2. Graph mode from a node → its blockers and followers → back — PARTIAL

What IS planned is corpus-graph navigation. `HYLLA.md:1012-1015`:
> - Graph view = a PROPER navigable knowledge-graph rendering (WebGL-grade, D2): fast layout +
>   pan/zoom/select/expand nav at real corpus scale (thousands of nodes), NEVER empty/fixture
>   states; research real React/WebGL graph stacks FIRST + pick best — right deps > small bundle
>   (size-limit bump authorized); NEVER port the old Solid renderer.

Landed units carry selection + neighborhood + camera focus — `docs/MVP_EXECUTION_PLAN.md:37`:
> FE3c,LANDED_PUSHED_CI_GREEN,"… locks canonical hylla@main 65,275/72,896 identity, exact NodeId/index
> + selected/neighborhood/link RGBA, camera focus, bounded continuation/drained/empty/error search
> behavior; live search.spec 12/12 across mobile/exact-768/desktop …"

A node inspector exists as a surface — `docs/MVP_EXECUTION_PLAN.md:230` (Em2):
> explicit split-node op on FE node inspector + trusted orch surface

**MISSING clauses:** (a) no ruling, unit or invariant describes entering a graph mode *from a
card/list item*; (b) "blockers" and "followers" are WORK-ITEM dependency semantics and exist
nowhere in the product graph — `blocked_by` appears only as cascade-record tooling
(`docs/HANDOFF.md`, `docs/CASCADE_METHODOLOGY.md`), which SPEC INV-213 keeps out of the corpus
graph (see row 3); (c) no navigation-history / back-stack clause anywhere — searches for
`breadcrumb`, `back button`, `navigation history` return nothing in the seven documents.

## 3. Kanban card IS a graph node; work items / runs / records / evidence as graph nodes and edges — ABSENT, and the current SPEC forbids it

`SPEC.md:730-731` (INV-213) rules the opposite for the corpus graph:
> **INV-213 — Every Hylla-spawned agent's full tool-call stream persists to a durable audit store, never to the corpus graph.** Cascade/product separation is ABSOLUTE: no workflow or agent metadata lands in the product graph, and no audit row lands in the corpus database. The RunDir transcript promotes to the durable store BEFORE the RunDir is GC'd.
> *F:* any audit row in the corpus database; any workflow or agent metadata node in the corpus graph; a RunDir GC'd before promotion.

The only text in the direction of the intention is a TEMPORARY block about cascade records, and it
speaks of Hylla *storage*, not of the graph — `HYLLA.md:940-945`:
> **CASCADE RECORDS ARE DELIBERATELY OUTSIDE THE GRAPH, AND THAT IS NOT A GAP.** Graphify indexes
> code. Records are transient process state and become Hylla's own storage once it dogfoods —
> queryable, with real deprecation, so an agent searching sees CURRENT state and history stays
> reachable without polluting the answer. **Never read "graphify is fresh" as saying anything about
> record accuracy; it indexes zero records.** Do not add records to the graph, and do not mint a
> parallel prose index of them.

Kanban is instead specified as a FOLD over an event stream, not as a projection of graph nodes —
`SPEC.md:768` (DES-183):
> Resume and replay over recorded step results, with the kanban event stream as the agent-honesty surface.

and `docs/MVP_DECISIONS_LOG.md:12760-12762` (DL-312) keeps "kanban-as-pure-fold" operative.

**MISSING clauses:** no document states that a card is a node, that work items / workflow runs /
cascade records / evidence are nodes and edges, or that the board and the graph are two views of
one store. Adopting the intention requires a new dated ruling that names INV-213 as superseded or
scoped (per HYLLA.md's precedence rule) — it is not merely unwritten, it is currently contradicted
for the corpus graph.

## 4. File and diff views in the UI — ABSENT

Word-boundary searches for `diff` across `SPEC.md`, `docs/MVP_EXECUTION_PLAN.md`,
`docs/PLATFORM_VISION.md`, `docs/DEFERRED.md` return exactly one unrelated hit
(`docs/DEFERRED.md:163`, `cargo-bloat per-crate byte snapshot + CI diff`). No "file view", "file
tree", "code view", "diff pane" or "editor pane" appears in any of the seven documents.

The nearest governing ruling is about what the app is FOR, and it explicitly leaves display open —
`docs/MVP_DECISIONS_LOG.md:11837-11840` (DL-294):
> **WHAT IT DOES NOT SAY.** It does not rule on what the app may DISPLAY. Killing *making* an edit from
> the app does not settle whether the app may SHOW a working band, and that remains open. It does not
> repeal the FE: the graph view, ingest launcher and trust popup are product surfaces on their own
> terms. It does not make the desktop app optional.

So a diff/file view is permitted but wholly unplanned: no DL, no unit id, no SPEC section.
The FE stack does carry CodeMirror 6 from terax (`docs/PLATFORM_VISION.md:9-10`), which is a
capability, not a plan.

## 5. Agent identity, tagging dropdown, orchestrator-owned workflows — PARTIAL

**PLANNED:** an agent id, ruled and keyed to the audit store —
`docs/MVP_DECISIONS_LOG.md:6020-6025` (DL-172 R1):
> **R1 — `agent_id` = PER WORKFLOW × NODE** (e.g. `wf-fusion/a1`). It is the `audit.db` query key; the
> probe proved retrieval via `runs_by_agent("probe-agent")`. Per-`agent_type` was rejected because it
> cannot separate two judge nodes in one workflow … A free-form user-declared id was rejected
> because nothing enforces uniqueness and a silent collision CORRUPTS attribution …

**PLANNED:** run lineage and a parent relationship, at admission —
`SPEC.md:746-747` (DES-180):
> - **Lineage SEMANTICS at admission.** The three run ids are NOT interchangeable … `definition_ancestry` is appended EXACTLY ONCE, on workflow admission, never on agent spawn.
> - **Admission is T1-strict.** Every entry carries a trusted invocation context whose capability is bound server-side to the parent's audit run. There is NO top-level branch: missing or invented lineage is a typed error and must not reset to depth 0.

**PLANNED:** branch is a first-class pinned scope — `HYLLA.md` §1 versioning and
`docs/PLATFORM_VISION.md:248-250` (R-E):
> **R-E Branches**: `ArtifactRef{artifact_id,branch}` mandatory non-empty; ONE db, branch =
> filterable, NEVER artifact-copy-per-branch. Lagom pins branch + snapshot/version bounds as
> fixed tool args per spawn. Graph/GDD tools expose these filter params uniformly.

**PLANNED (project):** `DL-301 · PROJECT TOMLs ARE GIT-TRACKED AND SHAREABLE, DBs LIVE PER PROJECT`
(`docs/MVP_DECISIONS_LOG.md:12166`), and the left-panel project/terminal binding at
`docs/MVP_DECISIONS_LOG.md:11826-11828` (DL-294):
> *"we just need to make sure that the project or whatever it is called on the left panel of the app connects to a durable and existing dir on the system that the 'orch agent' is called from, and that it is connected to a terminal session."*

**MISSING clauses:** (a) no ORCHESTRATOR id distinct from `agent_id` — the orchestrator is only ever
described as "a CLI harness the developer launches in an in-app terminal"
(`docs/MVP_DECISIONS_LOG.md:11823-11825`); (b) **no UI dropdown of any kind** — searches for
`dropdown`, `picker`, `selector`, `tag an agent` return no FE-tagging hit; (c) **no ownership
relation "workflow OWNED BY an orchestrator"** — lineage binds a run to its PARENT AUDIT RUN, which
is a spawn relation for budget/recursion control, not a declared ownership field, and nothing
lets a user query or set an owner.

## 6. Escalation chain agent → owning orch → meta-orch → user — PARTIAL

**PLANNED, and MVP not roadmap:** the suspend/resume + declared-timeout primitives —
`docs/MVP_DECISIONS_LOG.md:12705-12716` (DL-311 R2):
> **R2 — WHAT THE ENGINE OWES: suspend/resume as declarable primitives.**
> Durable continuation state a run resumes FROM, a resume surface, and a timeout whose value, recipient
> and expiry action all come from the DECLARATION. **None of the three exists today, and that is the
> real scope this ruling adds — accepted, not smuggled.** …
> **WHAT OUR CASCADE DEFINITION DECLARES:** that escalation SUSPENDS until a human answers.

and `:12724-12729`:
> **(b) MVP OWES SUSPEND/RESUME. All three pieces land before dogfood** — durable continuation state,
> a resume surface, and a timeout whose value, recipient and expiry action are DECLARED. … **a human-in-the-loop engine that cannot WAIT is not one** …

**PLANNED:** who may answer a suspended wait — `docs/MVP_DECISIONS_LOG.md:13207` (DL-327, the
highest-numbered ruling on this point):
> **THE RESPONSE-AUTHORITY COLLECTION LIVES ON EACH WAIT NODE.** Asked where the user-declared set of principals permitted to answer a suspended wait is declared — on the wait node, on the workflow definition, or in a settings relation — the developer took the recommendation: on each wait node. It is pinned with the definition the run suspended under, so the permitted set cannot change during a suspension, and different waits in one workflow may name different sets.

Owned by a live cascade — `docs/HANDOFF.md:280-281`:
> - **`45-workflow-autonomy` (`WA-v2`)** — events, the causal activation join, suspend/resume, retry,
>   response authority on wait nodes (DL-327).

Restated at `HYLLA.md:237-241`. The general principle that an escalation must be a modelled state
with an owner is at `docs/MVP_DECISIONS_LOG.md:11760-11763` (DL-292):
> **Every terminal state and every cap owes a DEFINED EXIT. "Escalate to a human" is a legitimate exit but it must be a MODELLED STATE with an owner — the absence of one is not an exit.**

**MISSING clauses:** the CHAIN as such. No document names a "meta-orchestrator", and no document
declares the ordered ladder agent → owning orchestrator → meta-orchestrator → user. What exists is
(i) a per-wait-node set of permitted responders and a declared timeout recipient (a flat, declared
target), and (ii) spawn lineage for budget/recursion. Nothing states that an unanswered escalation
climbs to the next principal, nothing defines a "meta-orchestrator" tier, and DL-311 explicitly
puts the behaviour in the DEFINITION rather than the engine (`:12687-12689`), so a chain would be
declared, not owed — but no shipped default definition declaring one is specified either.

## 7. Evidence as a field/edge on the node, pointing at code / spec / research doc / raw capture / another record — ABSENT

No hit in any of the seven documents for evidence-as-edge or evidence-as-field. `evidence` appears
throughout only as (a) a general acceptance-quality word (`HYLLA.md` §3, §5), (b) the
`docs/evidence/` directory of promoted artifacts, and (c) the concept-mapping sense at
`SPEC.md:436` (INV-126, "the membership is the evidence"), which is unrelated.

The nearest related rule is the OPPOSITE half of the intention — that reasoning must not live in a
narrative comment or doc — `HYLLA.md:1035-1049` (§8 comments rule):
> **COMMENTS AND DOCSTRINGS SAY WHY, NEVER HOW, NEVER HISTORY. THE CODE IS THE DOCUMENTATION.**
> … Provenance belongs in `docs/MVP_DECISIONS_LOG.md` (ratified intent) and git history; state belongs in `docs/HANDOFF.md`. Never in the source.

**MISSING clauses:** no typed evidence field or edge on any node; no enumeration of permitted
evidence targets (code / spec / research doc / raw capture / another record); no prohibition on
minting a file solely to hold reasoning. The cascade-record tooling has recently moved this way
(commit `6995f4f8` "evidence is the finding on the node, never its address"), but that is process
tooling under `.claude/skills/cascade/`, not a Hylla product plan, and it appears in none of the
planning or spec documents.

## 8. A declarable NON-AGENT command step in workflows — REQUIREMENT PLANNED; DESIGN IS AN OPEN DEVELOPER FORK

Confirmed exactly as stated. `docs/MVP_DECISIONS_LOG.md:13260` (DL-331 item 5 — no later DL amends
it; DL-332/333/334 touch only DL-329-331's tooling clauses, items 1-4):
> 5. **HYLLA WORKFLOWS OWE A DECLARABLE NON-AGENT COMMAND STEP** (developer: "our hylla workflows needs to allow for running commands like cleanup and things like that so users can set their workflows like this!"). Measured the same day: no definition can declare one — `Node` has five variants and `Agent` holds only an `agent_type` resolved to a claude/codex/omp harness adapter (`crates/hylla-workflow/src/def.rs`, `crates/hylla-runtime/src/routes.rs`), SPEC INV-209 locks the variant count at five, and INV-210 forbids ambient I/O in hooks. **This entry records the REQUIREMENT, not the design**: whether it is a sixth node primitive or a declared harness kind, and how it is authority-gated and audited, is an open fork for the developer.

Falsifier, same entry `:13262`:
> a Hylla workflow release claimed complete with no declarable command step and no ruling deferring it.

Current status, `docs/HANDOFF.md:229-232`:
> - **A declarable NON-AGENT command step in workflows** — cleanup and similar commands a user sets in
>   their own workflow (DL-331 item 5). No definition can declare one today, SPEC INV-209 locks the node
>   primitives at five, and the design (sixth primitive vs declared harness kind, gating, audit) is an
>   open developer fork. **No record owns it.**

Restated at `HYLLA.md:230-231`. The two constraints it must clear: `SPEC.md:715-719` (INV-209, five
primitives, asserted by `schema_node_kind_enumerates_five_primitives`) and `SPEC.md:721` (INV-210,
"Injected Hylla operations only, no ambient I/O").

**STATUS: unowned.** It has a DL number and a HANDOFF entry, but no cascade, no unit id, and no
design ruling.

## 9. Two-way live text sync phone↔desktop; secure remote link failing closed — ABSENT

The only mobile/remote plan is a post-MVP roadmap line with no content beyond connectivity.
`docs/PLATFORM_VISION.md:107`:
> 13. Mobile app; rmux/tmux connectivity over ssh (tailscale).

`docs/DEFERRED.md:24`:
> RM13,"mobile app + rmux/tmux over ssh (tailscale)","depends on stable desktop MVP + api surface","MVP shipped"

The one mobile invariant in SPEC is about payments only — `SPEC.md:34-35`:
> **INV-008 — Payment never ships inside a Hylla mobile app.** Activation is a passive pointer to hylla.io plus a magic-link unlock; no in-app payment UI (Apple Guideline 3.1.3/3.1.5).

Explicitly dropped from the workflow scope — `docs/MVP_DECISIONS_LOG.md:12760-12762` (DL-312) keeps
DL-10 OQ6's "dropped tillsyn daemon/PTY/**mobile**/Store" operative.

**MISSING clauses, all of them:** no character-by-character or CRDT/OT sync (searches for `CRDT`,
`yjs`, `automerge`, `live sync`, `character-by-character` return nothing relevant); no remote
transport (`websocket`, `SSE` appear only as `SSE/WS deferred` for the kanban poller,
`docs/MVP_DECISIONS_LOG.md:856`); no secure-link design; **no fail-closed clause for an absent
remote link**. `SPEC.md:474` (INV-140) currently states "MCP transport is stdio. The FE HTTP
devserver is not MCP", and DL-295 (`:11879-11883`) records that a long-lived two-way transport does
not exist — so the transport this intention needs is itself only ruled, not designed.

## 10. A plugin system, with core graph and GDD never plugin-reachable — PARTIAL (roadmap half only)

The one plugin plan is a post-MVP roadmap clause about harness declaration —
`docs/MVP_DECISIONS_LOG.md:12312-12317` (DL-304 item 4):
> RULED: the parser is NOT part of declaring a harness. The docs MUST tell users plainly that an unknown
> harness is not expected to work perfectly, and MUST state what is captured for audit. **ROADMAP, well
> after MVP:** expose the audit capture surface so a full plugin system lets a user add any harness by
> describing its stdout.

Adjacent but NOT this: the whole HARDCODES-NOTHING rule already gives users declaration-based
extensibility without a plugin mechanism (`HYLLA.md:54-79`), and open registries for events,
columns, hook kinds and the failure taxonomy (DL-312, INV-209) cover the extension points a plugin
system would otherwise serve.

**MISSING clauses:** (a) no plugin surface, loader, manifest, capability model or lifecycle is
specified anywhere; (b) **no clause stating the core graph and GDD are never plugin-reachable.**
The nearest analogues are capability boundaries for a different mechanism — `SPEC.md:721` (INV-210,
hooks get "Injected Hylla operations only, no ambient I/O") and the lagom seal / pinned-argument
authority model (`HYLLA.md:107-121`, `docs/PLATFORM_VISION.md:251-258` R-F/R-G). Those bind hooks
and spawned agents, not plugins, and cannot be cited as covering a plugin boundary.

---

### Method note

`rg` used throughout (never `grep --no-ignore`; on this machine `grep` is `ugrep` and rejects that
flag). Word-boundary `-w` searches used for `diff`, `remote`, `websocket`, `SSE` after substring
searches produced false positives (`PLAN` matching `LAN`). Absence statements above are scoped to
the seven named documents and are stated as "no hit in these files", not as capability-absence
claims about the codebase (HYLLA §12).
