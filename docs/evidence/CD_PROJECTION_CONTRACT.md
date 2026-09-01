# CD projection contract — node set, edge weight derivation, unresolved-import class

**Status: EVIDENCED FORK, DELIBERATELY UNRESOLVED.** This memo supplies measurements, not a pick.
Two questions are left open for a developer ruling and are marked **FORK-W** (weight derivation) and
**FORK-O** (orientation). One question — the unresolved-import class — is decided here, because the
node record asks for a decision on that one and the measurement supports it.

**THE TWO SENTENCES THAT GOVERN THIS MEMO:**

1. **DL-149 ruled the edge set is WEIGHTED. It did not rule weighted BY WHAT.** Its operative text
   is exactly two clauses long: *"Ruling: compute communities over the `imports` edge set, weighted.
   Containment carries LOW OR ZERO weight."* (`docs/MVP_DECISIONS_LOG.md:3987-3988`). No derivation
   is named anywhere in DL-149 or in SPEC DES-140.
2. **NO RECORD RULES THE ORIENTATION AT ALL.** DES-140 is silent on it; `Edge` is directed;
   the graphify reference symmetrizes. Any orientation this project ships is a NEW ruling, and
   presenting one as following from DL-149 or DES-140 would be a fabrication.

---

## 0. Provenance of every measurement in this memo

| Item | Value |
| --- | --- |
| Corpus | `/Users/evanschultz/Developer/hylla/hylla/main/.hylla/dogfood.db`, mtime `2026-07-22 21:36`, 283 066 368 bytes — a REAL ingest of THIS repository. Copied byte-for-byte to session scratch and served from the copy; the on-repo file was never opened by a writer. |
| Artifact scope | `hylla@main` (the corpus also holds `graph-e2e-growth@main`, which is EXCLUDED from every figure below). |
| Read surface | `hylla-fe-api` `graph_view`, which is `Storage::edges(EdgeQuery { scope, ..Default::default() })` at `crates/hylla-fe-api/src/api.rs:402-405`. `snapshot: None` = HEAD open windows. Cursor-drained; the response reported `truncated: false`, `edge_total: 72896`. **No SQL, no external `sqlite3`, no direct table read was used anywhere.** |
| Binary | `devserver` built at `CARGO_TARGET_DIR=/private/tmp/hylla-gate`, run on `127.0.0.1:4971` (NOT the pinned 4952) against the scratch copy. |
| Partitioner | Deterministic weighted Louvain written for this memo (undirected, and Leicht-Newman directed). Sorted node order, lower-label tie-break, no randomness. **Hylla ships no community detection** — there was nothing in-repo to partition with. |

**HONEST LIMITS, stated rather than implied.**
* The corpus is ~6 weeks stale relative to HEAD (`graph_stats` reports 921 `code.File`; the current
  tree differs). Every count below is TRUE OF THAT INGEST and is a hint to re-derive against a fresh one.
* It is a dim-8 vector corpus; the devserver refused `EMBEDDING_DIM=1536` with
  `VectorDimMismatch { existing: 8, configured: 1536 }`. Irrelevant to edge topology, recorded for reproducibility.
* Louvain is a **modularity-family** partitioner. DES-140 rules **Infomap / the map equation**. The
  partitions below are therefore a *proxy for how much the choice moves the grouping*, not a
  prediction of Hylla's shipped partition. Where the arms differ under a proxy they will differ
  under Infomap too; where they are identical under a proxy, that is weaker evidence.
  **Nothing in this memo should be read as a measured Infomap result.**

Corpus census, read through `graph_stats` and `graph_view`:

```
edges_by_kind        : contains 63569 | depends_on 3588 | imports 5024 | references 935
edges_by_confidence_tier : EXTRACTED 69562 | AMBIGUOUS 3554
hylla@main           : code.File 917 | code.ImportTarget 640 | imports edges 5024
```

---

## 1. Clause 2 — is there a weight field? THREE SURFACES, REPORTED INDEPENDENTLY

**All three say NO. A weight column present in storage and absent on the model would have changed the
whole fork; it is absent on all three, so the fork stands.**

### Surface 1 — the model struct, `crates/hylla-model/src/edge.rs:203-235`

Re-derived at read time. Ten fields, verbatim in declaration order:

```rust
pub struct Edge {
    pub from: NodeId,
    pub to: NodeId,
    pub edge_family: EdgeFamily,
    pub relation_kind: Option<SmolStr>,
    pub scope: Scope,
    pub algo_provenance: SmolStr,
    pub confidence: f32,
    pub confidence_tier: ConfidenceTier,
    #[serde(default)]
    pub veracity: Option<f32>,
    pub version: SnapshotWindow,
}
```

**NO WEIGHT FIELD.** `veracity` is not one — its own docstring at `:223-229` says it is a *"Durable
external-fact weight in `[0.0, 1.0]` (weighted-graph ruling 2026-07-12; DL-33 OQ2)"* that *"STAYS
`None`: no production path writes `Some` on edges until EG1"*. It is a retraction axis, it is `None`
on every production edge, and it is not a topological weight.

### Surface 2 — the libsql adapter schema, `crates/hylla-storage-libsql/src/schema.rs:98-113`

Re-derived at read time. The whole `edges` DDL, verbatim:

```sql
CREATE TABLE IF NOT EXISTS edges (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    from_id TEXT NOT NULL,
    to_id TEXT NOT NULL,
    edge_family TEXT NOT NULL,
    relation_kind TEXT NOT NULL DEFAULT '',
    algo_provenance TEXT NOT NULL,
    confidence REAL NOT NULL,
    confidence_tier TEXT NOT NULL,
    veracity REAL,
    version_start INTEGER NOT NULL,
    version_end INTEGER,
    PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, version_start)
);
```

**NO WEIGHT COLUMN.** Thirteen columns; the only two numeric non-temporal ones are `confidence` and
`veracity`. Note also the PRIMARY KEY: `(…, from_id, to_id, edge_family, relation_kind, version_start)`
— **the storage layer cannot represent a multiplicity between one from/to pair at one snapshot even
if ingest tried to write one.** The dedup at mint (§3) is reinforced by the key, not merely by it.

### Surface 3 — the wire DTO, `crates/hylla-fe-api/src/dto.rs:262-275`

Re-derived at read time. `GraphViewEdge`, the slim projection the FE graph renders, carries exactly
four fields:

```rust
pub struct GraphViewEdge {
    pub from: NodeId,
    pub to: NodeId,
    pub edge_family: EdgeFamily,
    pub relation_kind: Option<String>,
}
```

**NO WEIGHT FIELD**, and its docstring at `:256-261` enumerates what it drops — *"only the per-edge
provenance body (`scope`, `algo_provenance`, `confidence`, `confidence_tier`, `veracity`, `version`
window) is dropped"* — a list containing no weight either. `crates/hylla-mcp/src/tools/read.rs` ships
no edge DTO of its own (`edges: Vec::new()` at `:252` and `:449` are `hylla_model::Edge` vectors).

### Corroborating negative sweep

`rg -n "pub weight|weight:" crates/ app/src-tauri/src` returns 20 hits and **every one is the search
rerank blend** — `veracity_weight` / `activation_weight` in `crates/hylla-config/src/weights.rs:68,71`,
`crates/hylla-search/src/rank.rs:122,124`, and their call sites. **Zero belong to an edge row.**

> **CONSEQUENCE FOR THE CONTRACT.** The projection MUST synthesize its weight. There is nowhere to
> read one from, at any layer. DL-149's "weighted" is therefore an instruction to the *projection*,
> not a description of the *store*.

---

## 2. Clause 3 — the double-granularity question, ANSWERED

### The mint, re-derived

`crates/hylla-ingest/src/builder/code.rs:1571-1598` mints **two edges from one import**, both
originating at the importer's `code.File` node:

```rust
if let Some(f) = &file_edge
    && let Some(to_file) = file_ids.get(f)
{
    push_import_edge(… imports_edge(from_id, to_file, &scope, version, ConfidenceTier::Extracted));
}
if let Some(decl_id) = &decl_edge {
    push_import_edge(… imports_edge(from_id, decl_id, &scope, version, ConfidenceTier::Extracted));
}
```

So a resolved symbol import yields **file→file AND file→decl**. A file-granularity projection that
maps the decl to its owning file sees the same relationship twice.

### The dedup, re-derived — why raw edge count cannot supply a weight

`code.rs:1411-1423`:

```rust
fn push_import_edge(seen: &mut HashSet<(NodeId, NodeId)>, edges: &mut Vec<Edge>, edge: Edge) {
    if edge.from == edge.to {
        return;
    }
    if seen.insert((edge.from.clone(), edge.to.clone())) {
        edges.push(edge);
    }
}
```

with the docstring *"all `imports` edges share the verb, so the pair identifies the edge."* `seen_edges`
is allocated once per `link_imports` call at `code.rs:1508` and threaded through the whole corpus pass,
so **multiplicity between a given (from, to) is exactly one, corpus-wide.** Confirmed structurally by
the storage PRIMARY KEY in §1.

**Multiplicity is therefore NOT lost — it is relocated.** It survives only as the number of DISTINCT
decl nodes inside the target file that the importer reached. That is the only counting signal the
edge set still carries, and it exists solely because of the second granularity.

### MEASURED census (hylla@main, 5024 imports edges)

| Class | Count | Share |
| --- | ---: | ---: |
| file → file (`code.File` target) | **529** | 10.5 % |
| file → decl (target resolves to a `code.File` via `contains`) | **941** | 18.7 % |
| file → `code.ImportTarget` (unresolved) | **3554** | 70.7 % |
| file → target with no owning file | **0** | 0 % |

Every one of the 5024 edges originates at a `code.File` node (0 non-file sources measured).

**The decisive measurement:**

```
distinct (fromFile,toFile) pairs from file->file edges  : 529
distinct (fromFile,ownerFile) pairs from file->decl     : 522
pairs covered by BOTH granularities                     : 522
file->decl pairs with NO sibling file->file edge        :   0
```

**So the two granularities never disagree on WHICH file pair exists.** Collapsing changes only the
WEIGHT, never the edge set. Dropping one granularity is asymmetric:

| Choice | Resulting file-pairs | Pairs lost vs collapse | What is lost |
| --- | ---: | ---: | --- |
| **COLLAPSE** (map decl→owner file, union) | 529 | 0 | nothing structural; multiplicity becomes a choice |
| **DROP file→decl** (keep file→file only) | 529 | **0** | the ONLY multiplicity signal in the edge set — every pair falls to weight 1 |
| **DROP file→file** (keep decl-derived only) | 522 | **7** | the whole-module-import class (see below) |

The 7 pairs a decl-only projection loses are all **whole-module / default-export imports**, which mint
a file edge and no decl bind, e.g.
`app/src/main.tsx → app/src/app/App.tsx`,
`app/src/modules/explorer/lib/iconResolver.ts → …/fileIcons.ts` and `→ …/folderIcons.ts`,
`crates/hylla-ingest/tests/fixtures/xfile/ts/consumer.ts → …/index.ts`.
This is the documented `whole-module imports = file-edge only` behaviour, and it is exactly the
re-export shape.

Multiplicity, once collapsed, is far from flat:
`decl-edges-per-pair` = `{1:351, 2:85, 3:38, 4:25, 5:6, 6:5, 7:3, 8:2, 9:1, 11:1, 12:2, 14:1, 23:1, 28:1}`,
**max 28 decls on a single file pair.**

### What each choice does to a RE-EXPORTING module — MEASURED, and the answer is surprising

68 candidate re-exporting modules (`lib.rs` / `mod.rs` / `index.ts`) exist in scope. Their measured
in-degree in the `imports` edge set:

```
in-deg(file->file) / decl-edges-landing-on-it / node
    2     4  app/src/modules/theme/themes/index.ts
    1     0  crates/hylla-ingest/tests/fixtures/xfile/ts/index.ts
    0     0  crates/hylla-model/src/lib.rs
    0     0  crates/hylla-storage/src/lib.rs
    0     0  crates/hylla-search/src/lib.rs        … (and every other crate root)
file->file in-edges landing on a re-exporting module: 3 of 529 (0.6%)
file->decl edges whose OWNER is a re-exporting module: 4 of 941 (0.4%)
```

**Every Rust `lib.rs` in this workspace has in-degree ZERO in the resolved imports set.** The
re-export hop is not the risk the clause anticipated, because the resolver chases through it to the
origin file — and because a cross-crate `use hylla_model::X` never reaches a file at all (§4). The
measured re-export exposure is 3 edges of 529.

**So, for a re-exporting module, on this corpus:**
* **COLLAPSE** — the re-exporter is transparent. The importer is attributed to the ORIGIN file, and
  the re-exporter accrues no weight it did not earn. Weight on those 3 pairs is `mean 2.33, max 3`,
  against `mean 2.78, max 29` for everything else: re-exporters are *not* inflated.
* **COUNT SEPARATELY** (decl nodes stay first-class in the projection) — a re-exporting module's
  decls are `pub use` re-exports whose origin lies elsewhere, so the decl nodes carrying the weight
  sit in the ORIGIN file's containment subtree, not the re-exporter's. The re-exporter becomes a
  near-isolate: measured in-degree 0 for 66 of 68 candidates.
* **DROP file→file** — loses precisely the whole-module/default-export class, which is *the*
  re-export access pattern in TypeScript (`import App from "./app/App"`, `from "./index"`). 7 pairs,
  4 of them in `app/`. This is the choice a re-exporting module is actually harmed by.

> **CONTRACT LANGUAGE THIS SUPPORTS (not a ruling):** a projection at file granularity should
> COLLAPSE, because the pair set is provably identical either way (0 divergent pairs measured) and
> only COLLAPSE preserves both the whole-module class and the multiplicity signal. Whether the
> collapsed weight is 1 or the decl count is **FORK-W**, below.

---

## 3. Clause 1 + FORK-W — candidate weight derivations, each with its MEASURED partition consequence

All figures: `hylla@main`, file granularity, arm = symmetrize-SUM, unresolved class EXCLUDED, over
917 `code.File` nodes.

| # | Derivation | Definition | Directed edges | Total weight | Max | Communities | Largest | Singletons | Q |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **D1** | unit weight, collapsed | every surviving file pair = 1.0 | 529 | 529 | 1 | **575** | **66** | 543 | 0.8901 |
| **D2** | raw multiplicity | file→file edge + one per distinct decl reached | 529 | 1470 | 29 | **578** | **49** | 543 | 0.8898 |
| **D3** | decl multiplicity only | count of distinct decls reached; whole-module pairs drop to 0 | 522 | 941 | 28 | **584** | **45** | 548 | 0.8925 |
| **D4** | out-share normalised | importer's decl count on that pair ÷ importer's total decl imports | 529 | 251.59 | ≤1 | **587** | **31** | 543 | 0.9355 |
| **D5** | `Edge.confidence` as weight | the one per-edge scalar the model DOES carry | 529 | 529 | 1 | **575** | **66** | 543 | 0.8901 |

**Measured effects on GROUPING, which is what clause 1 asks for:**

* **The derivation moves the partition, but modestly at file granularity when the unresolved class is
  excluded.** Pairwise Rand index between the D1–D4 partitions: `0.9946 – 0.9978`. That number is
  flattered by 543 singletons, so read the **largest-community** column instead: it moves **66 → 49 →
  45 → 31**, i.e. the biggest cluster shrinks by **53 %** from D1 to D4. **Multiplicity weighting
  fragments the largest cluster; normalisation fragments it further.**
* **D5 is byte-identical to D1 whenever the unresolved class is excluded**, because
  `crates/hylla-ingest/src/builder/code.rs:1049-1052` sets `ConfidenceTier::Ambiguous => 0.5, _ => 1.0`
  and *every* resolved imports edge is `Extracted`. Measured: 1470 edges at confidence 1.0, 3554 at
  0.5. **D5 only becomes a distinct derivation under ADMIT** — where it is exactly a half-weighting of
  the unresolved arm, and it visibly matters: largest community `218 → 212`, second `197 → 109`.
* **D3 is the only derivation that removes edges**, dropping the 7 whole-module pairs and adding 5
  singletons (543 → 548). It is the one candidate whose node set differs.
* **D2's weight is not a proxy for import "strength" in any semantically clean sense.** It counts
  distinct DECLS bound, so `use foo::{A, B, C}` outweighs `use foo::Everything` 3:1, and a
  whole-module import scores 1. That is a real property the developer is choosing, not a defect.

**FORK-W IS NOT RESOLVED HERE.** DL-149's text supplies no basis to prefer any row of that table. The
measurements say the choice is real and bounded; they do not say which is right.

---

## 4. Clause 4 — the unresolved `code.ImportTarget` class: **EXCLUDE**, with the count

### The mint, re-derived

`code.rs:1430-1472` `emit_ambiguous` mints one synthetic `code.ImportTarget` node per
`(language[, importer-dir], specifier)` and one edge to it, at `ConfidenceTier::Ambiguous`. Confidence
is `0.5` (`code.rs:1049-1052`). Both the `External | Ambiguous` resolution (`code.rs:1615`) and the
re-export CYCLE case (`code.rs:1600-1613`) route here.

### MEASURED degree — the number an exclusion is unfalsifiable without

```
code.ImportTarget nodes in hylla@main         : 640
…with at least one in-edge                    : 640   (none are orphans)
in-edges (all imports, all Ambiguous)         : 3554  = 70.7% of the 5024 imports edges
MAXIMUM in-degree reached by one such target  : 220   (hylla@main/import:Rust:super)
```

Top of the distribution, and the comparison that decides it:

```
 220  import:Rust:super              173  import:TypeScript:react
 136  import:Rust:pretty_assertions  108  import:Rust:hylla_model
  94  import:Rust:std::collections    88  import:Rust:camino
  88  import:TypeScript:@/lib/utils   78  import:Rust:serde

max in-degree of a REAL code.File node (collapsed-pair basis): 72   (mean 5.44, median 3.0)
code.ImportTarget nodes exceeding the maximum FILE in-degree : 8
```

**The hub is real and it is 3× the largest real file.** This is not an asserted risk.

### What ADMIT actually does to the grouping — MEASURED

```
EXCLUDE      | FILE communities=575 largest= 66 singletons=543  top5=[66,43,36,26,20]
ADMIT all    | FILE communities=189 largest=218 singletons=171  top5=[218,197,72,71,52]
Rand index on the FILE node set, EXCLUDE vs ADMIT = 0.8795
```

And the disqualifying detail — **what the two giant ADMIT communities are made of**:

```
community size 218 | anchored by TypeScript:react(173), @/lib/utils(88), @hugeicons/core-free-icons(70)
community size 197 | anchored by Rust:super(220), pretty_assertions(136), hylla_model(108), std::collections(94)
community size  72 | anchored by Rust:serde_json(38), std::time(27), std(27), std::path(25)
community size  71 | anchored by TypeScript:vitest(52)
```

**Under ADMIT the top two communities are "the TypeScript half of the repo" and "the Rust half of the
repo", glued by `react` and by `super`.** The partition detects LANGUAGE and TEST-HARNESS membership,
not architecture. A hub sweep confirms the effect is monotone in hub degree:

```
ADMIT targets with in-degree < 2    | communities=576 largest= 65   (≈ EXCLUDE)
ADMIT targets with in-degree < 10   | communities=345 largest= 66
ADMIT targets with in-degree < 50   | communities=240 largest= 98
ADMIT targets with in-degree < 100  | communities=195 largest=134
ADMIT all                           | communities=189 largest=218
```

### DECISION: **EXCLUDE `code.ImportTarget` from the projection node set.**

Basis: the class supplies 70.7 % of the imports edges but concentrates them on 8 nodes exceeding any
real file's degree, and admitting them produces a measured partition whose largest clusters are
language buckets. `code.ImportTarget` is already excluded from the FE graph by
`crates/hylla-fe-api/src/dto.rs:170`
(`pub const DECL_LEVEL_EXCLUDED_KINDS: &[&str] = &["registry.SlotAnchor", "code.ImportTarget"];`), so
EXCLUDE is also the consistent choice across surfaces.

### THE PRICE OF THAT DECISION, STATED — and it is high

EXCLUDE is right, and it is expensive, and the memo will not hide the second half. Classifying all
640 targets by specifier:

| Class | Nodes | In-edges | Max deg |
| --- | ---: | ---: | ---: |
| third-party / external (`react`, `serde`, `camino`, `pretty_assertions`) | 330 | 1670 | 173 |
| **relative path, IN-REPO but unresolved** (`@/lib/utils`, `@/modules/tabs`) | 116 | 596 | 88 |
| **Rust `super`/`crate`/`self`, IN-REPO module-relative** | 120 | 579 | 220 |
| **workspace crate, IN-REPO cross-crate** (`hylla_model`, `hylla_storage`) | 48 | 371 | 108 |
| Rust `std`/`core`/`alloc` | 26 | 338 | 94 |

**1546 of the 3554 unresolved edges (43.5 %) are relationships INSIDE this repository** that the
import resolver failed to resolve to a file — every cross-crate edge in the workspace, every Rust
`super::`/`crate::` module-relative import, and every TypeScript `@/` alias import. EXCLUDE discards
all of them.

The measured cost: **543 of 917 files (59.2 %) have zero surviving imports edges and become
singletons**, and the resolved graph has 575 weakly-connected components with a largest of 66.

**This is an INGEST RESOLVER GAP, not a projection property, and it should be recorded as such rather
than absorbed silently into the projection contract.** `crates/hylla-model/src/lib.rs` having
in-degree 0 while `import:Rust:hylla_model` has in-degree 108 is a resolver defect with a name. A
third arm — *admit only the in-repo-resolvable subset, or resolve them at ingest instead* — is
visible in the numbers above and is a **separate developer question this memo does not answer**.

---

## 5. Clause 5 + FORK-O — the orientation fork, EVIDENCED AND LEFT UNRESOLVED

### The three facts, all re-derived at read time

**(a) `Edge` IS DIRECTED.** `crates/hylla-model/src/edge.rs:192`, verbatim:

> `/// A directed, provenance-carrying relationship between two nodes.`

and it carries `pub from: NodeId` / `pub to: NodeId` (`:205`, `:207`). An `imports` edge runs
**importer → imported**: `imports_edge(from_id, to_file, …)` at `code.rs:1577-1583`, where `from_id`
is the importing file.

**(b) THE GRAPHIFY REFERENCE SYMMETRIZES.** Re-derived from
`~/.local/share/uv/tools/graphifyy/lib/python3.10/site-packages/graphify/cluster.py:157-158`, verbatim:

```python
    if G.is_directed():
        G = G.to_undirected()
```

**And it does so UNWEIGHTED.** `rg -n "weight" cluster.py` returns **zero matches**, and the stable
graph it partitions is built as `stable = nx.Graph()` at `:34` with `stable.add_edge(src, tgt, **attrs)`
at `:45` — an undirected simple graph in which a reciprocal directed pair collapses to ONE edge whose
attributes are overwritten by the later `add_edge`, never summed. **The reference implementation
therefore answers neither the weight question nor the symmetrization-rule question; it has no weights
to combine.** DL-149's "weighted" is a deliberate departure from it.

**(c) DES-140 IS SILENT ON ORIENTATION WHILE NAMING A FLOW OBJECTIVE.** `SPEC.md:446`, verbatim and
in full:

> `In MVP scope. Objective = Infomap / the map equation; edge set = imports-weighted; the resolution parameter is declared and fails loud when absent (INV-116).`

`SPEC.md:448` and `:450` add constraints on resolution limit, Leiden, SBM and versioning. **The word
"directed", "undirected", "orientation" and "symmetriz-" appear nowhere in DES-140.** DL-149
reinforces the flow framing at `docs/MVP_DECISIONS_LOG.md:3998`: *"the ruled edge set is a genuine
FLOW graph, and Rosvall & Bergstrom's map equation is the objective built for flow"* — a flow
objective is defined on a DIRECTED random walk, yet nothing rules that the walk be directed here.

### THE MEASUREMENT THAT DECIDES HOW MUCH THE FORK MATTERS: reciprocity

```
file->file only            : directed pairs = 529, reverse also present =  4 (0.756%), undirected pairs = 527
collapsed file-granularity : directed pairs = 529, reverse also present =  4 (0.756%), undirected pairs = 527
collapsed + ImportTarget   : directed pairs = 4083, reverse also present = 4 (0.098%), undirected pairs = 4081
self-loops in the collapsed pair set: 0
```

**Reciprocity is 0.756 % — 2 mutual file pairs out of 527.** This is the number clause 5 demands, and
it is the number that governs the fork's weight: **on THIS corpus the two arms are nearly, though not
exactly, equivalent.** Rust's module system and TypeScript's import graph are both near-acyclic at
file level, so symmetrization discards almost no information.

### ARM 1 — PRESERVE DIRECTION (map-equation flow)

Weight `w(u→v)` is the importer→imported flow. Infomap's random walker follows `imports` in the
direction dependency actually points. Requires teleportation, since 543 files (EXCLUDE) or 171
(ADMIT) are dangling/isolated — a parameter DES-140 does not declare.

MEASURED (Leicht-Newman directed Louvain, EXCLUDE, D1): `communities=576, largest=43, singletons=543,
Qd=0.8921`, versus symmetrized `communities=575, largest=66`. **Rand index vs sym-SUM = 0.9976.**
The largest community splits `66 → 43`.

Under ADMIT the arms separate much further: D1 `communities 189 → 185`, largest `218 → 322`,
**Rand index 0.9329** — the ADMIT hubs are strongly asymmetric (everything imports `react`; `react`
imports nothing), so direction carries real signal there.

### ARM 2 — EXPLICITLY DEFINED SYMMETRIZATION

An undirected weight must state how a reciprocal pair and a one-way pair each combine. Two
candidates, both fully specified:

* **SYM-SUM.** `w{u,v} = w(u→v) + w(v→u)`. One-way pair keeps its weight unchanged; reciprocal pair
  gets the sum, so mutual dependence is rewarded.
* **SYM-MAX.** `w{u,v} = max(w(u→v), w(v→u))`. One-way pair unchanged; reciprocal pair takes the
  stronger direction only, so mutual dependence is NOT rewarded.

MEASURED, every derivation, both node sets: **SYM-SUM and SYM-MAX differ on exactly 2 undirected
pairs, and produce an IDENTICAL partition — Rand index 1.000000 in all ten configurations tested.**
The only trace is modularity, e.g. D1/EXCLUDE `Q = 0.8901` (SUM) vs `0.8893` (MAX).

**This is a measured near-equivalence, and its cause is stated so nobody generalises it:** it holds
BECAUSE reciprocity is 0.756 %. It is a property of this corpus, not of the rule. A corpus with high
reciprocity would separate SUM from MAX sharply, and the contract must still SAY which it uses —
"symmetrize" without naming the combinator is exactly the silently-unexplainable weight DL-149's
critics would object to.

### Grouping consequence, all arms, all derivations

| Node set | Derivation | sym-SUM | sym-MAX | DIRECTED | RI SUM/MAX | RI SUM/DIR |
| --- | --- | --- | --- | --- | ---: | ---: |
| EXCLUDE | D1 | 575 / 66 | 575 / 66 | 576 / 43 | 1.000000 | 0.997600 |
| EXCLUDE | D2 | 578 / 49 | 578 / 49 | 577 / 43 | 1.000000 | 0.997781 |
| EXCLUDE | D3 | 584 / 45 | 584 / 45 | 584 / 45 | 1.000000 | **1.000000** |
| EXCLUDE | D4 | 587 / 31 | 587 / 31 | 587 / 31 | 1.000000 | **1.000000** |
| ADMIT | D1 | 189 / 352 | 189 / 352 | 185 / 322 | 1.000000 | 0.932900 |
| ADMIT | D2 | 187 / 422 | 187 / 422 | 187 / 395 | 1.000000 | 0.976607 |
| ADMIT | D3 | 195 / 404 | 195 / 404 | 190 / 394 | 1.000000 | 0.967223 |
| ADMIT | D4 | 189 / 324 | 189 / 324 | 187 / 306 | 1.000000 | 0.951444 |

(`communities / largest`, over the arm's own universe.)

**FORK-O IS NOT RESOLVED HERE.** Both arms are argued and both are measured. The evidence says: under
the recommended EXCLUDE node set the arms are close but not identical (largest community 66 vs 43
under D1), and the SUM/MAX sub-choice is measurably inert on this corpus while remaining a required
declaration. **Nothing in DL-149, DES-140, `Edge`, or the graphify reference decides it.**

---

## 6. Clause 6 — the fork, stated plainly

* **DL-149 ruled the edge set is `imports`, WEIGHTED, with containment at low or zero weight. It did
  not rule weighted BY WHAT.** The ruling text is `docs/MVP_DECISIONS_LOG.md:3987-3988` and contains
  no derivation. **FORK-W (D1 / D2 / D3 / D4 / D5) is a developer ruling.** Any claim that a
  particular derivation follows from DL-149 is false.
* **NO RECORD RULES THE ORIENTATION.** DES-140 (`SPEC.md:444-450`) is silent on it while naming a
  flow objective; `Edge` is directed (`edge.rs:192`); the graphify reference symmetrizes and is
  unweighted (`cluster.py:157-158`, `:34`). **FORK-O (preserve direction / SYM-SUM / SYM-MAX) is a
  developer ruling.** Any claim that an orientation follows from DES-140 is false.
* **THE MODEL CARRIES NO WEIGHT ON ANY OF THREE SURFACES** (§1), and imports edges are deduplicated to
  multiplicity one at mint and by the storage PRIMARY KEY (§2), so the weight MUST be derived and the
  derivation MUST be written into this contract explicitly.

### What the contract owes, once the two forks are ruled

1. Node set: `code.File` only (`code.ImportTarget` EXCLUDED — §4), read through
   `EdgeQuery { scope, kinds: ["imports"], snapshot }`.
2. Granularity: COLLAPSE file→decl onto the decl's owning `code.File` (§2 — measured to change no pair).
3. Weight: **FORK-W, unruled.**
4. Orientation: **FORK-O, unruled**; if symmetrized, the combinator must be NAMED, not implied.
5. Containment at low or zero weight, per DL-149 — untouched by this memo.
6. The 1546 in-repo edges stranded in the unresolved class (§4) recorded as an ingest resolver gap.

---

## 7. SELF-AUDIT — every claim against the tool call backing it

| # | Claim | Backing | Verdict |
| --- | --- | --- | --- |
| 1 | `Edge` has 10 fields, none a weight | Read `edge.rs:170-259` | **VERIFIED** |
| 2 | `edge.rs:192` says "A directed, provenance-carrying relationship" | Read `edge.rs:192` | **VERIFIED** |
| 3 | `veracity` is `None` on production edges | Read `edge.rs:223-231` docstring | **VERIFIED** (from the docstring; not probe-confirmed at runtime) |
| 4 | libsql `edges` DDL has 13 columns, no weight | grep `schema.rs:98-113` (line-numbered DDL) | **VERIFIED** |
| 5 | PRIMARY KEY forbids per-snapshot multiplicity | Same DDL, `:112` | **VERIFIED** |
| 6 | `GraphViewEdge` has 4 fields, no weight | Read `dto.rs:250-299` | **VERIFIED** |
| 7 | Every `weight` identifier in the workspace is rerank blend | `rg "pub weight\|weight:"` over `crates/`, `app/src-tauri/src` | **VERIFIED** |
| 8 | `push_import_edge` dedups on `(from,to)`; `seen_edges` is per-corpus-pass | Read `code.rs:1408-1423`, `:1508` | **VERIFIED** |
| 9 | Two granularities minted from one import | Read `code.rs:1530-1631` | **VERIFIED** |
| 10 | `emit_ambiguous` mints `code.ImportTarget` at `Ambiguous` | Read `code.rs:1425-1473` | **VERIFIED** |
| 11 | Ambiguous confidence = 0.5, Extracted = 1.0 | Read `code.rs:1042-1065` | **VERIFIED** |
| 12 | `EdgeQuery` = scope/kinds/from/to/snapshot | Read `query.rs:97-118` | **VERIFIED** |
| 13 | `graph_view` reads via `EdgeQuery{scope,..Default}`, HEAD | Read `api.rs:389-409` | **VERIFIED** |
| 14 | DL-149 text at `:3987-3988` | Read `MVP_DECISIONS_LOG.md:3975-4002` | **VERIFIED** |
| 15 | DES-140 text at `SPEC.md:446`; silent on orientation | Read `SPEC.md:440-453` | **VERIFIED** |
| 16 | graphify `to_undirected()` at `cluster.py:157-158` | Read `cluster.py:150-165` | **VERIFIED** |
| 17 | graphify clustering is unweighted; `nx.Graph()` at `:34` | Read `cluster.py:28-49`; `rg weight cluster.py` = 0 hits | **VERIFIED** |
| 18 | Corpus is a real ingest of this repo, artifact `hylla@main` | `GET /artifacts`, `GET /graph_stats` on the live devserver | **VERIFIED** |
| 19 | 5024 imports edges; 529/941/3554 split; 917 files; 640 targets | `POST /graph_view` + `cd8_analyze.py` | **VERIFIED (MEASURED)** |
| 20 | 522 pairs covered by both granularities; 0 decl-only pairs; 7 lost by dropping file→file | `cd8_analyze.py`, `cd8_reexport.py` | **VERIFIED (MEASURED)** |
| 21 | Re-exporters: 3/529 file→file in-edges; every Rust `lib.rs` in-degree 0 | `cd8_reexport.py` | **VERIFIED (MEASURED)** |
| 22 | ImportTarget max in-degree 220 (`import:Rust:super`); 8 exceed max file in-degree 72 | `cd8_analyze.py` | **VERIFIED (MEASURED)** |
| 23 | 1546/3554 unresolved edges are in-repo; 371 cross-crate | `cd8_unresolved.py` (crate names read from `crates/`) | **VERIFIED (MEASURED)** |
| 24 | ADMIT top communities anchored by `react` / `super` | `cd8_hubs.py` | **VERIFIED (MEASURED)** |
| 25 | Reciprocity 4/529 directed (0.756 %), 2 undirected pairs | `cd8_analyze.py`, `cd8_partition.py` | **VERIFIED (MEASURED)** |
| 26 | SYM-SUM ≡ SYM-MAX partition, RI 1.000000, all 10 configs | `cd8_partition.py` | **VERIFIED (MEASURED)** |
| 27 | Directed vs symmetrized: RI 0.9976 (EXCLUDE/D1), 0.9329 (ADMIT/D1) | `cd8_partition.py` | **VERIFIED (MEASURED)** |
| 28 | All D1–D5 partition tables | `cd8_partition.py`, `cd8_conf.py` | **VERIFIED (MEASURED)** |
| 29 | Louvain ≠ Infomap; these are proxies | Stated as a limit, not a claim | **N/A — LIMIT DECLARED** |
| 30 | Corpus is ~6 weeks stale vs HEAD | `ls -la .hylla/` mtime `2026-07-22 21:36` | **VERIFIED** |
| 31 | Infomap behaviour on these arms | not run — no Infomap in repo or in the Python env | **UNVERIFIED — could not retrieve.** Tried: `rg` for Louvain/Leiden/Infomap in `crates/`; `import networkx/igraph/numpy/scipy` all `ModuleNotFoundError`. Reported rather than modelled. |

**Clauses satisfied with MEASURED evidence:** 1 (D1–D5 partition consequences), 3 (granularity census
+ re-export in-degrees), 4 (640 targets, max in-degree 220, ADMIT/EXCLUDE partitions), 5 (reciprocity
0.756 %, all three arms partitioned).
**Clauses satisfied by RE-DERIVED BYTES rather than by a runtime probe:** 2 (three surfaces —
struct, DDL, DTO read directly; a weight column's absence is a byte fact, not a measurement).
**Clauses satisfied by REASONING over cited primary text:** 6 (the fork is unresolved because no
record resolves it — an absence argued from the full quoted text of DL-149 and DES-140).
**Nothing in this memo rests on Infomap behaviour, which was not run.**
