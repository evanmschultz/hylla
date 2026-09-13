# Hylla Org — storage, sharding and veracity findings

**The DB choice is SHELVED to roadmap. This file records what was verified so the decision is cheap
when it is taken, and names the MVP constraints that keep the door open.** Nothing here is an MVP
commitment except §5.

## 1. No single OSS system meets the requirements

Requirements: vector + keyword + graph traversal over one copy · billions-to-trillions of nodes ·
horizontal sharding · Apache-2.0-compatible licence · no compiled policy a user cannot override.

Rejected on LICENCE alone (read from LICENSE blobs, not badges): Neo4j GPL-3.0 · FalkorDB SSPL ·
ArangoDB BUSL-1.1 · SurrealDB BUSL-1.1 · Memgraph BUSL + Enterprise licence · TigerGraph proprietary
core. Kuzu is ARCHIVED. Weaviate is BSD-3 outside `wl/`, proprietary inside.

**NebulaGraph — rejected, and the reasoning generalises.** OSS full-text requires EXTERNAL
Elasticsearch 7.x fed ASYNCHRONOUSLY by a separate Raft Listener; OSS has zero vector search; the
OSS manual documents a silent `10 records by default` cap. Last OSS release `v3.8.0`, 2024-05-17,
verified against the GitHub API — commits continue but no release in over two years, while
§2's pin policy requires a release TAG. Enterprise publishes no price; AWS Marketplace lists
$4,000/mo per storage node and $2,000/mo per query node, per-node and time-bounded with a startup
kill-switch. **Neither edition exposes a scoring or rerank hook, and snapshots are backup artifacts
with no read path — the model is HEAD-only.** Hylla's window model and pushed-down temporal
predicates would move up into the application: strictly worse than embedded libsql.
**The decisive objection is epistemic: there is no public Enterprise manual, so every Enterprise
capability is a pricing-table row label. A capability we cannot read at a pinned version cannot be
designed against.**

**Dgraph** is closest — Apache-2.0, all three modalities over one copy — and fails on sharding:
placement is whole-PREDICATE granular, which scales the number of edge TYPES, not the size of the
largest one. A knowledge graph's mass sits in a few huge predicates.

## 2. The shape that works is two keys, not one system

Meta duplicates deliberately: TAO is the record, Unicorn a separate inverted index. **TAO shards by
object id; Unicorn by result id.** Two systems exist because the modalities want incompatible
physical layouts, and one partition key cannot serve both.

**Replacement invariant for "no duplicate storage", which forbids the only thing that demonstrably
works:** ONE system of record; every other copy is a DERIVED INDEX, droppable and rebuildable from
it. The failure mode to design against is not cost, it is **silent index divergence** — an index
that missed writes and returns confidently incomplete results, which is worse than one being down,
because a down index is loud. At 10^12 edges a rebuild must be incremental and resumable or it is
not a recovery path.

## 3. Partitioning: range prefix, topic-led

**Verified as Bigtable/Spanner's shipped model**, not novel. Bigtable's worked example IS the
proposal (`com.google.maps/index.html` — hostnames reversed for locality). Spanner's directory is
"a set of contiguous keys that share a common prefix", and Spanner states it CANNOT infer locality
— which is why the key must be DECLARED, matching §1's first rule.

- **RANGE, never hash.** Hashing the prefix keeps intra-artifact locality and destroys same-topic
  locality — it pays the cost and discards the benefit.
- **Skew and locality do NOT fight.** Splitting a contiguous range yields contiguous sub-ranges;
  locality is lost only at the split boundary. Bigtable auto-splits at ~100-200 MB with ZERO
  semantic input. **Taxonomy supplies order, runtime supplies balance, and they never negotiate.**
  Budget ~1.8× on the hot shard regardless (Slicer's measured 30-180% of mean).
- **`type` belongs in slot 2, never slot 1.** A leading component must be high-cardinality; AWS
  rates a low-cardinality leading key "Bad", and HBase's bar is "dozens or hundreds (or more)".
  Hylla's type vocabulary is ~6. Bigtable's own multi-tenant key is `tenant#type#id#date`.
  **Open: a repo containing a `docs/` tree is code AND documents, and a key component cannot be
  corrected by UPDATE.** Settle what `type` means for a mixed artifact before it enters the key.
- **Topic is NOT the DL-253 profile.** Profile is HOW TO SUMMARIZE; topic is WHAT IT IS ABOUT. They
  cross both ways, and binding placement to profile would make a prompt-quality decision trigger
  data movement. Reuse profile's identity RULE (NFC-exact, user-declared), never its axis.
- **A routing tier returns LOCATIONS, so staleness degrades to latency. A global secondary index
  returns RESULTS, so staleness degrades to wrong answers.** Keep cross-shard navigation on the
  location side. Bigtable's three-level metadata addresses 2^34 tablets — four orders of headroom.

**REFUTED: "cross-partition edges get their own partition" is not a named pattern.** The field says
edge-cut and vertex-cut, and cut edges are a cost to MINIMISE, not a population to relocate. A
partition keyed on "is-cross-topic" is the low-cardinality failure above with one value. The shipped
alternative is EDGE REPLICATION AT BOTH ENDPOINTS. JanusGraph on its own vertex partitioning:
"high overhead and is not production-ready. We generally discourage usage of this feature", and
explicit partitioning only pays "when the graph grows into the 10s of billions of edges".

**UNMEASURED PREMISE, and the whole topic argument rests on it:** that topic predicts Hylla's edges.
Structural edges are containment and imports, which follow ECOSYSTEM, not subject — two Rust
projects in unrelated fields share `serde`. Likely pays for papers and books, weakly for code.
**The resolution is an experiment, not an argument: measure the fraction of import edges whose
endpoints share a candidate topic prefix versus share `artifact_id`.** It needs a multi-topic
corpus, which does not exist yet.

## 4. Veracity is four variables, three of which are new

Existing and unchanged: `confidence` (provenance trust) and `activation` (usage decay). `activation`
is NOT a credibility dimension and must not be recruited as one.

- **`veracity`** — durable external fact, DOI-keyed. Already shipped, and the retraction sync's
  FIXED THREE-VALUE map over retraction kinds is its producer.
- **`stance`** — CiTO 2.9.0 vocabulary collapsed to SUPPORTING / CONTRASTING / MENTIONING. CiTO is
  the only candidate with a named INVERSE for every predicate, which a bidirectional graph needs.
- **`reliance`** — the mention-versus-reliance damper. Cheap reproducible proxy: SECTION OF
  OCCURRENCE. A claim load-bearing in Methods or Results is not the same as one in an Introduction.

**`stance` and `reliance` are properties of the CITATION and belong on the EDGE, not on the claim.**
A claim cited by fifty papers has fifty stances; collapsing them onto the node destroys the signal.

**Propagation is DEPTH-1 EVIDENCED ONLY.** van der Vet & Nijveen 2016: "propagation of retracted
results through directly citing articles is a real scenario. On the other hand, in our case study,
we have not seen propagation of a retracted result beyond those directly citing articles." Deeper
bubbling is a hypothesis and must damp hard.

**Decompose INTERNALLY, present ONE number EXTERNALLY.** Lee, Alarcon & Capiola 2022 measured the
canonical three-dimension trust model and found it does not survive: "respondents appeared to report
general perceptions of trustworthiness rather than ability, benevolence, and integrity separately."
NewsGuard is the deployed precedent — nine weighted criteria internally, one score plus a band
externally.

**Claim granularity comes from SciFact, not scite.** scite is paper-level despite its marketing.
SciFact defines a claim as "an atomic verifiable statement expressing a finding about one aspect of
a scientific entity or process, which can be verified from a single source", produced by
DECOMPOSING THE CITING SENTENCE without seeing the cited abstract. Best reported model: 60.6
sentence-level F1 — **which makes extracted stance a FLAG, never a verdict**, exactly as §1 already
rules for refutation.

**The AP standard is a ranked shortlist, not a name.** ClaimReview (schema.org) is the only
claim-level machine-readable candidate; IFCN is editorial certification; C2PA is the only AP
membership verified from a primary registry and is ASSET PROVENANCE, not claim truth. ClaimReview
and IFCN compose rather than compete.

## 5. What MVP owes so none of this needs a refactor

The only rows here that bind today:

1. **EVERY EDGE CARRIES BOTH IDS (DL-217).** Edges currently carry NO identity at all. `stance` and
   `reliance` live on edges and evolve as evidence accumulates, so a stance edge must close and
   reopen like any versioned row. A path id alone cannot express that — two versions share it by
   design. **Retrofitting identity onto a populated edge table is the expensive version of this.**
2. **`veracity` becomes a STRUCT, not a float**, even while only its retraction field is populated.
   Changing a float to a struct across nodes, edges, the rank blend and every serving path after
   real data exists is the refactor this row prevents.
3. **Edge `veracity` stops being hardcoded `None`.**
4. Traversal expressed as SET OPERATIONS over sorted id lists, never `neighbors(id) -> Vec<Id>` in a
   loop — that signature encodes "a hop is cheap" into every caller.
5. Per-hop fan-out limit plus truncation REPORTING. TAO caps ~6000, Unicorn ~5000; the agreement is
   not a coincidence.
6. `ChangeSet` scope equals the partition key, so every write is single-shard by construction.
7. Never compare scores across shards or modalities; BM25 is not comparable without global term
   statistics.
8. The temporal bound is a FILTERABLE COLUMN ADJACENT TO THE VECTOR, or a pin degrades to
   post-filtering and silently wrecks recall.
9. Deletion means MASKED, not erased.

*Falsifiable, for §5: an edge written with no uuid; a `veracity` float surviving in `hylla-model`; a
traversal API returning a materialised neighbour Vec.*
