# DGraph Schema — Hylla Storage Adapter

This document is the prose explainer for `schema.dql`. It is **not** embedded
into the adapter binary. The adapter embeds `schema.dql` directly via
`//go:embed schema.dql`; no parser, no marker-block extraction, no fenced
content stripping. The DQL file is raw declarations from the first byte to the
last and gets handed unmodified to the DGraph `Alter` RPC at startup.

Authoritative sources: SPEC §2.10 (StoragePort), SPEC §4.1 (predicates),
SPEC §4.7 (storage shape), POLYGLOT IX.4 (polyglot graph schema contract).

## Purpose

`schema.dql` declares the DGraph predicates and node types that back the
StoragePort 9-method contract from SPEC §2.10:

- `UpsertArtifact` / `DeleteArtifact` exercise the `Artifact` type predicates.
- `WriteNode` / `WriteNodes` / `ReadNode` / `QueryNodes` exercise the `Node`
  type plus its extension predicates.
- `WriteEdge` / `WriteEdges` exercise the `Edge` type predicates.
- `Close` is adapter lifecycle only; no schema impact.

The schema is the only declarative contract DGraph itself enforces. Every
other invariant in SPEC §2.10 (forward-only ingest, scope-gate, fail-loud
validation, the Kind-prefix to extension-pointer pairing) is enforced
procedurally by the adapter — see "Forward-Only Invariant" below.

## Predicate Groups

The DQL file groups predicates into five families that mirror the
`internal/ports/storage.go` DTO shape:

1. **Universal node predicates** — the 16 fields carried by every `Node`
   regardless of kind. Map one-to-one with `ports.NodeCore` (SPEC §4.1
   universal predicates).
2. **Extension predicates** — the fields populated only when a Node's Kind
   prefix matches the corresponding extension. Map to `ports.CodeNodeExt`,
   `ports.DocNodeExt`, `ports.ConceptNodeExt`, `ports.PaperNodeExt`, and
   `ports.DepNodeExt` (SPEC §4.2.1 + §4.2.2). The Kind prefix to extension
   pointer pairing is procedural (enforced by `NodeCore.Validate(&node)` in
   the port layer before any write), not a DGraph schema constraint.
3. **Node-locator-contract predicates** — the 12 fields carrying CST-anchored
   positional metadata and file hashing for parser-independent round-trip
   support (SPEC §6.7.5, drop_020). Fields include byte/line/column boundaries
   (`start_byte`, `end_byte`, `start_line`, `end_line`, `start_col`, `end_col`),
   file path, region/file hashing, symbol signature, and visibility. Hashing
   normalization: `file_raw_hash` is xxHash64 of raw file bytes (authoritative
   for byte-offset gating); `file_norm_hash` and `region_hash` are xxHash64 of
   normalized bytes (LF + strip-BOM + strip-trailing-horizontal-ws) to support
   Båge round-trip consistency.
4. **Edge predicates** — the 12 fields carried by every `Edge`, including the
   per-edge version window, confidence tier, and provenance metadata for
   inferred edges (SPEC §4.1 edge contract, §6.7.8 confidence tier).
5. **Artifact metadata predicates** — the 4 fields carried by every
   `Artifact` (SPEC §3.1.1 ArtifactRef as foundation key + §2.10
   `ArtifactMeta`).

## Index Rationale

Index choices follow the dominant query shapes that StoragePort callers
exercise. Each index is justified by a specific port method or invariant; no
predicate carries an index "just in case."

- `@index(hash)` on `artifact_id`, `branch`, `node_id`, `kind`, `language`,
  `language_id`, `enrichment_algo_provenance`, `enrichment_algo_version`,
  `enrichment_status`, `package_import_path`, `domain`, `file_path`,
  `file_raw_hash`, `file_norm_hash`, `visibility`, `source_node_id`,
  `target_node_id`, `relation_kind`, `algo_provenance`, `confidence_tier`,
  `edge_source_file`, `source_url`, `content_hash` — these are the
  equality-filter primaries. `QueryNodes` filters on (artifact_id, branch,
  kind); `ReadNode` filters on (artifact_id, branch, node_id); cross-artifact
  edge walks filter on (relation_kind, algo_provenance); edge trust filtering
  filters on (confidence_tier); inferred-edge evidence lookup filters on
  (edge_source_file); artifact lookups filter on (artifact_id, branch);
  locator-contract lookups filter on (file_path, visibility, file_raw_hash,
  file_norm_hash). Hash indexes are cheaper than `exact` for pure equality
  lookups, which is the only access pattern these predicates carry.
- `@index(exact)` on `slug`, `doi`, `dep_name`, and `dep_surface` — these
  are externally-stable identity keys or primary JOIN predicates. `slug` and
  `doi` obey the slug-stability invariant (SPEC §1.1.18) and DOI convention.
  `dep_name` and `dep_surface` use `@index(exact)` because `DepDrift` must
  fetch all dep.* nodes for an artifact and then identify rows by exact module
  name and surface string; `exact` rather than `hash` allows future equality
  filters inside DQL without sacrificing range-query capability.
- `@index(int)` on `version_start`, `version_end`, `edge_version_start`,
  `edge_version_end`, `heading_level`, `publication_year` — these support the
  version-window range filters that SPEC §3.1.2 historical reads and SPEC
  §3.1.13 forward-only ingest validation depend on, plus heading-level /
  publication-year range queries.
- `@index(float)` on `algo_confidence` — confidence thresholds (e.g. "edges
  with confidence ≥ 0.7") are a documented edge query shape per SPEC §4.1.
- `@index(bool)` on `enrichment_review_due` — the hot-path scan that selects
  re-enrichment candidates per SPEC §4.1.1; boolean index lets the scan be
  a fast filter rather than a full predicate sweep.
- `@index(hour)` on `created_at`, `updated_at`, `ingest_timestamp` —
  ingest-window range queries are coarse-grained (per-hour is sufficient
  resolution); finer indexing would inflate index size without serving any
  current query path.
- No index on `summary`, `content`, `docstring`, `algo_metadata`,
  `edge_metadata`, `edge_source_region`, `artifact_description`, `start_byte`,
  `end_byte`, `start_line`, `end_line`, `start_col`, `end_col`, `region_hash`,
  `signature` — these are large free-text or JSON-string payloads, or
  positional metadata that is read as secondary payload after a primary
  index hit, with no committed primary equality or range query path.
  Indexing them would inflate the schema footprint without serving any
  StoragePort method. Free-text or full-text search over these is reserved
  for a separate retrieval layer (out of scope for the rebuild's MVP graph
  storage contract).

## JSON-String Metadata Bags

`algo_metadata` and `edge_metadata` are declared as plain `string` rather
than DGraph object predicates. Both carry serialized JSON written by the
adapter from `ports.Edge.AlgoMetadata` (`map[string]any`) and
`ports.Edge.Metadata` (`map[string]any`) respectively.

Rationale:

- The bag shapes are open-ended. DGraph schema enforcement would either
  freeze a key vocabulary (contradicting SPEC §4.1's open-enumeration
  edge metadata contract) or require declaring every key as its own
  predicate (exploding the schema with one entry per algorithm parameter).
- JSON serialization keeps the contents opaque to DGraph indexing while
  still being queryable via downstream readers that parse the string.
- The adapter is the sole writer of these strings and the sole consumer
  on read; no other component reasons over the internal JSON structure
  from inside DGraph itself.

This shape mirrors `ports.ArtifactMeta.Description` and the other free-text
predicates: DGraph stores it, no index, the adapter owns the contents.

## Dep Node Extension Predicates

`dep_name`, `dep_version`, `dep_surface`, and `dep_ecosystem` are the four
fields that power Hylla's cross-surface dependency drift detection. They are
populated only for `dep.*` nodes (e.g. `dep.Module`) and empty for every
other node family — `omitempty` in the adapter drops them from the DGraph
mutation when not applicable, so they do not pollute non-dep rows.

| Predicate | Index | Purpose |
|---|---|---|
| `dep_name` | `@index(exact)` | Canonical module path / package name (e.g. `github.com/foo/bar`). Primary JOIN key across surfaces. |
| `dep_version` | _(none)_ | Declared version string (e.g. `v1.2.3`). Read as secondary payload after the `dep_name` hit; no range query. |
| `dep_surface` | `@index(exact)` | Which surface declared this node: `"manifest"` (go.mod / package.json) or `"lock"` (go.sum / package-lock.json). `DepDrift` groups by `dep_name` and compares across surfaces. |
| `dep_ecosystem` | `@index(hash)` | Package ecosystem (e.g. `"go"`, `"npm"`). Scopes multi-ecosystem artifacts so a module name collision across ecosystems is not falsely joined. |

### DriftChecker JOIN design

`Adapter.DepDrift` (drift.go) implements `ports.DriftChecker.DepDrift`:

1. A DQL query fetches every current-version row for the artifact scoped by
   `eq(artifact_id, $aid) AND eq(version_end, <OpenVersionEnd>)`.
2. Rows are filtered to `dep.*` kinds client-side (kind prefix check in Go).
3. Rows are grouped in Go by `(dep_name, dep_ecosystem)` — one `surfaces`
   struct per logical module collecting the `ManifestVersion` and `LockVersion`.
4. After grouping, three DriftKind variants are computed:
   - `DriftVersionMismatch`: both surfaces present, versions differ.
   - `DriftMissingLock`: manifest present, lock absent.
   - `DriftOrphanLock`: lock present, manifest absent.
   - No finding when both surfaces carry the same version.
5. Results are sorted by `(Module, Kind)` for deterministic output.

DGraph lacks a native GROUP BY aggregate, so the Go-side grouping is the
correct pattern. The per-artifact dep row count is bounded (typically hundreds
per artifact), so the in-process grouping is safe and simple to reason over.

## Confidence Tier and Provenance Predicates

`confidence_tier`, `edge_source_file`, and `edge_source_region` capture the
derivation tier and evidence site for edges, per SPEC §4.1 edge contract and
§6.7.8 three-tier edge sourcing:

- `confidence_tier` (`string @index(hash)`) — categorical edge-derivation tier
  (one of "EXTRACTED", "INFERRED", "AMBIGUOUS"). Classifies how the edge was
  derived: EXTRACTED for tree-sitter structural or LSP semantic edges (exact,
  high trust); INFERRED for heuristic or cross-code↔non-code edges (lower
  confidence); AMBIGUOUS for unresolvable or multiple-candidate references.
  Indexed for consumer-side trust filtering (e.g., "find all EXTRACTED edges").

- `edge_source_file` (`string @index(hash)`) — file path where an inferred edge
  reference lives. Used with `edge_source_region` to locate the evidence site
  for INFERRED edges in non-code files (e.g., YAML config naming a handler, or
  Dockerfile CMD invoking a binary). Distinct from the §6.7.5 node-locator
  predicates, which locate a node's own source region. Non-empty for INFERRED
  edges; empty for EXTRACTED / AMBIGUOUS. Indexed for evidence-site lookups
  when flagging stale references on rename (SPEC §6.7.8).

- `edge_source_region` (`string`) — byte-region description within
  `edge_source_file` where the evidence of an inferred reference is located.
  Used for drift detection and stale-reference flagging. Not indexed (read as
  secondary payload after `edge_source_file` hit).

All three predicates are populated by the adapter from the `ports.Edge` DTO:
`ConfidenceTier` → `confidence_tier`; `Provenance.SourceFile` →
`edge_source_file`; `Provenance.SourceRegion` → `edge_source_region`.
Validation of non-empty `confidence_tier` is enforced by `Edge.Validate()` in
the port layer before any write (SPEC §2.10 fail-loud invariant).

## Forward-Only Invariant

SPEC §3.1.13 makes the (`artifact_id`, `branch`, `node_id`) triple
forward-only: a write that sets `version_start` below the current row's
`version_start` is rejected. SPEC §3.1.2 separately mandates that any
historical row carry a closed `version_end` (otherwise the row is
considered current).

This invariant is enforced **procedurally by the adapter**, NOT by DGraph
schema. The schema declares `version_start` and `version_end` as plain
indexed integers; the adapter:

1. On every `WriteNode` / `WriteNodes` / `WriteEdge` / `WriteEdges`, reads
   the current row for the (artifact_id, branch, node_id) triple inside
   the same transaction.
2. Compares the caller-supplied `Version.Start` against the existing row's
   `version_start` and rejects writes that rewind.
3. On a forward write, closes the prior row's `version_end` before
   appending the new row.

The schema cannot express this contract on its own because DGraph's
declarative constraints have no notion of "compare against existing row
value." Surfacing the procedural ownership here keeps the design boundary
explicit: schema = predicate shapes + index choices; adapter = invariant
enforcement.

Forward-only also does not block delete. `DeleteArtifact` tombstones the
artifact and removes its associated Node and Edge rows; this is distinct
from rewinding a version window per SPEC §2.10.

## Embedding Contract

The adapter file in this directory uses:

```
//go:embed schema.dql
var schemaDQL string
```

(or equivalent) and passes `schemaDQL` directly to DGraph's `Alter` RPC at
startup. The embedded payload is the file's bytes from start to EOF —
including the comment lines, which DGraph's schema parser ignores per its
documented `#` line-comment grammar.

`SCHEMA.md` (this file) is **not** embedded. Removing or renaming it has
zero effect on the adapter binary. It is documentation for human readers
and CI lints; the source of truth for the DGraph alteration is
`schema.dql`.

No marker-block extraction, no fenced-code parsing, no `extractDQLBlock`
helper. The droplet's design constraint (root R2 CE-8) is direct embed: the
DQL file is the embedded payload as-is, and any future deviation from that
contract requires its own droplet, not an ad-hoc parser insertion.

## References

- SPEC §2.10 — Rebuild StoragePort specification (the 9-method contract,
  fail-loud invariants, `ArtifactMeta`, `NodeQuery`).
- SPEC §4.1 — node and edge predicate contract; open-enumeration edge
  metadata.
- SPEC §4.7 — storage shape; query scoping; version-pinned reads.
- POLYGLOT IX.4 — polyglot graph schema contract; cross-language node-kind
  prefix convention; per-kind extension layering.
