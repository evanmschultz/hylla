// Package dgraph — see client.go for the package doc. This file declares the
// edge-write + artifact-delete surface of the StoragePort interface:
//
//   - WriteEdge: single-edge write with fail-loud validation and forward-only
//     check, mutated via DGraph CommitNow JSON mutation.
//   - DeleteArtifact: cascade delete for an artifact and all associated nodes
//     and edges, returning ports.ErrArtifactNotFound on absent scope.
//
// The companion batch fan-out, WriteEdges, lives in batch.go and delegates
// per-item writes back through *Adapter.WriteEdge to avoid duplicated mutation
// logic.
//
// Authoritative source: SPEC §2.10 StoragePort.WriteEdge + StoragePort.DeleteArtifact;
// SPEC §4.1 edge contract; SPEC §3.1.1 ArtifactRef as foundation key;
// SPEC §3.1.13 forward-only ingest.
//
// AC mapping (drop_011.drop.droplet_11_3):
//   - A1: exactly two exported methods on *Adapter — WriteEdge, DeleteArtifact.
//   - A2: checkOpen first in WriteEdge.
//   - A3: checkOpen first in DeleteArtifact.
//   - A4: WriteEdge wraps validation with `dgraph: WriteEdge: validate:`.
//   - A5: WriteEdge runs forward-only edge-version check before mutation
//     (live-only round-trip; integration-tested in droplet 11_6).
//   - A6: edgeToJSON encodes nil metadata as empty string and sets
//     dgraph.type=Edge.
//   - A7: DeleteArtifact returns ports.ErrArtifactNotFound so
//     errors.Is(err, ports.ErrArtifactNotFound) succeeds on miss.
//   - A8: closed-guard + validation matrix tests run without Docker; live
//     mutation/delete tests gate on HYLLA_INTEGRATION=1 (droplet 11_6).
package dgraph

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/dgraph-io/dgo/v250/protos/api"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// errClientNotInitialized is the sentinel returned by edge / batch / artifact
// write paths when the adapter passed checkOpen but the underlying dgo client
// pointer is nil — e.g. a caller hand-constructed *Adapter{} (test scenarios)
// or a future adapter-lifecycle bug leaves the dgo client unset while closed
// is still false. Fail-loud per [[fail-loud-always]]: never panic on a
// partial-init adapter, never silently no-op the write.
var errClientNotInitialized = errors.New("dgraph: client not initialized")

// WriteEdge writes a single graph edge to DGraph via a CommitNow JSON
// mutation. Per droplet_11_3 acceptance criteria A2 + the root CE-3 ordering
// invariant the FIRST executable statement is a.checkOpen(), strictly before
// any validation or mapping. Order of operations:
//
//  1. a.checkOpen() — closed-adapter fast-path; returns errClosed via the
//     sentinel from client.go.
//  2. edge.Validate() — fail-loud invariants from ports.Edge.Validate per
//     SPEC §2.10 (non-empty ArtifactRef.ArtifactID/Branch + non-empty
//     Source/Target/RelationKind/AlgoProvenance, AlgoConfidence in [0, 1]).
//     Per R3 (2026-05-22) ArtifactRef is now part of the edge contract so
//     the validation step rejects unscoped edges before any txn work.
//  3. nil-client guard — protects against partially-initialized *Adapter so
//     tests + buggy lifecycle paths get a structured error rather than a
//     panic. The unit-test surface (open Adapter{} with no live conn) stops
//     here for the validation-success path; live mutation tests run under
//     HYLLA_INTEGRATION=1 in droplet 11_6.
//  4. lookupEdgeScope — pre-mutate QueryWithVars that fetches the current
//     edge_version_start for the (artifact_id, branch, source_node_id,
//     target_node_id, relation_kind) tuple. The query is scope-filtered by
//     (artifact_id, branch) sourced FROM edge.ArtifactRef so it cannot
//     observe forward-only state from a sibling branch (cross-branch no-
//     poisoning per R3 AC A8).
//  5. forward-only check — if the lookup reports an existing edge with
//     edge_version_start > incoming Version.Start, return a structured
//     "forward-only violation" error per SPEC §3.1.13. No mutation runs.
//  6. edgeToJSON — maps the ports.Edge DTO + edge.ArtifactRef scope to the
//     DGraph predicate JSON payload, encoding AlgoMetadata + Metadata maps
//     as JSON strings per AC A6 + root DQL-D2 absorption. dgraph.type is
//     set to "Edge".
//  7. Mutate(CommitNow=true) / Discard-on-defer — the standard dgo write
//     pattern (Context7 /dgraph-io/dgraph canonical Go-client form). Query
//     + Mutate share the same txn so a racing writer cannot slip a row
//     between the forward-only check and the set.
//
// All non-validation errors wrap with `dgraph: WriteEdge: <stage>:` for
// readable error chains. Validation errors wrap with
// `dgraph: WriteEdge: validate:` per AC A4.
//
// Scope binding (R3 STRENGTHENED 2026-05-22): ports.Edge now carries an
// ArtifactRef field symmetric with NodeCore.ArtifactRef. The adapter reads
// scope directly from edge.ArtifactRef rather than resolving it via a
// source-node lookup (the R2 approach was scope-ambiguous across DGraph rows
// for the same node_id in different (artifact_id, branch) tuples — see
// SPEC §3.1.1 foundation-key). Edge.Validate enforces both ArtifactID and
// Branch non-empty per [[fail-loud-always]] so this code path never sees an
// empty-scope edge.
func (a *Adapter) WriteEdge(ctx context.Context, edge ports.Edge) error {
	if err := a.checkOpen(); err != nil {
		return err
	}
	if err := edge.Validate(); err != nil {
		return fmt.Errorf("dgraph: WriteEdge: validate: %w", err)
	}
	if a.client == nil && a.txnFactory == nil {
		return fmt.Errorf("dgraph: WriteEdge: %w", errClientNotInitialized)
	}

	// Each retry attempt opens a FRESH transaction so that an aborted
	// CommitNow txn (single-use DGraph contract) does not poison subsequent
	// retries. The lookupEdgeScope read and Mutate share the same fresh txn
	// per attempt so optimistic-concurrency conflict detection is correct —
	// and the uid bound from the lookup makes the write an in-place update
	// rather than a duplicating insert on re-ingest.
	if err := mutateWithAbortRetry(ctx, func(mctx context.Context) error {
		txn := a.newTxn()
		defer func() { _ = txn.Discard(mctx) }()

		uid, existingVersion, err := a.lookupEdgeScope(mctx, txn, edge)
		if err != nil {
			return fmt.Errorf("dgraph: WriteEdge: %w", err)
		}
		if existingVersion > edge.Version.Start {
			return fmt.Errorf(
				"dgraph: WriteEdge: forward-only violation: incoming edge_version_start %d < current %d for %s/%s->%s",
				edge.Version.Start, existingVersion, edge.ArtifactRef.String(), edge.SourceNodeID, edge.TargetNodeID,
			)
		}

		// Encode INSIDE the closure so the uid bound by the per-attempt lookup
		// is stamped onto the row written this attempt: "" → fresh insert,
		// the existing edge's uid → in-place update (idempotent re-ingest).
		payload, err := edgeToJSONWithUID(edge, uid)
		if err != nil {
			return fmt.Errorf("dgraph: WriteEdge: encode: %w", err)
		}
		_, err = txn.Mutate(mctx, &api.Mutation{SetJson: payload, CommitNow: true})
		return err
	}); err != nil {
		return fmt.Errorf("dgraph: WriteEdge: mutate: %w", err)
	}
	return nil
}

// lookupEdgeScope issues a pre-mutate DQL query that fetches any existing
// edge row's edge_version_start for the (artifact_id, branch, source_node_id,
// target_node_id, relation_kind) tuple. The query is scope-filtered by
// (artifact_id, branch) sourced from edge.ArtifactRef per R3 (2026-05-22)
// so it CANNOT observe forward-only state from a sibling branch.
//
// Cross-branch no-poisoning (R3 AC A8): writing edges in branch X must not
// see forward-only violations from branch Y's existing edges with the same
// (source, target, relation) triple. The R2 approach (resolve scope from a
// source-node lookup) was ambiguous when DGraph held rows for the same
// node_id under different (artifact_id, branch) tuples — per SPEC §3.1.1
// foundation-key, node_ids are globally unique by path-construction but
// DGraph queries within an artifact still need explicit scope filters. R3
// closes the gap by reading the scope from the edge DTO itself, which
// Edge.Validate has already proven non-empty.
//
// Returns:
//   - uid: the existing edge row's uid (""  when no row matches → fresh insert
//     path). WriteEdge binds this onto the SetJson payload so a re-ingest of the
//     same (artifact_id, branch, source, target, relation) tuple UPDATES the row
//     in place rather than inserting a duplicate (the §3.1.13 idempotent
//     re-ingest contract — re-running ingest must not multiply edges).
//   - existingVersion: the maximum edge_version_start of any existing edge
//     row matching the tuple, else 0 (insert path).
//   - error: transport / parse failures wrap with stage prefix.
//
// The query fetches uid alongside edge_version_start in a SINGLE QueryWithVars
// so WriteEdge still issues exactly one pre-mutate query per attempt (the
// existing AC A5 contract) while gaining the upsert-uid binding.
func (a *Adapter) lookupEdgeScope(ctx context.Context, txn dgraphTxn, e ports.Edge) (string, int64, error) {
	const q = `query edgeScope($aid: string, $br: string, $src: string, $tgt: string, $rel: string) {
  existing(func: eq(artifact_id, $aid)) @filter(eq(branch, $br) AND eq(source_node_id, $src) AND eq(target_node_id, $tgt) AND eq(relation_kind, $rel) AND type(Edge)) {
    uid
    edge_version_start
  }
}`
	resp, err := txn.QueryWithVars(ctx, q, map[string]string{
		"$aid": e.ArtifactRef.ArtifactID,
		"$br":  e.ArtifactRef.Branch,
		"$src": e.SourceNodeID,
		"$tgt": e.TargetNodeID,
		"$rel": e.RelationKind,
	})
	if err != nil {
		return "", 0, fmt.Errorf("query edge scope: %w", err)
	}

	var parsed struct {
		Existing []struct {
			UID              string `json:"uid"`
			EdgeVersionStart int64  `json:"edge_version_start"`
		} `json:"existing"`
	}
	if len(resp.Json) > 0 {
		if err := json.Unmarshal(resp.Json, &parsed); err != nil {
			return "", 0, fmt.Errorf("parse edge scope: %w", err)
		}
	}

	var (
		uid             string
		existingVersion int64
	)
	for _, row := range parsed.Existing {
		if uid == "" {
			uid = row.UID
		}
		if row.EdgeVersionStart > existingVersion {
			existingVersion = row.EdgeVersionStart
		}
	}
	return uid, existingVersion, nil
}

// DeleteArtifact removes the artifact identified by ref along with all
// associated nodes and edges scoped to (artifact_id, branch). Per AC A3 the
// FIRST executable statement is a.checkOpen(). Per the [[fail-loud-always]]
// invariant both ArtifactID and Branch must be non-empty — an absent or empty
// value is rejected with a wrapped validation error rather than silently
// coerced. Per AC A7 an absent artifact returns an error where
// errors.Is(err, ports.ErrArtifactNotFound) succeeds — never (nil) on a
// lookup miss.
//
// Order of operations:
//
//  1. a.checkOpen() — closed-adapter fast-path; returns errClosed via the
//     sentinel from client.go.
//  2. Validate ref.ArtifactID != "". Empty ArtifactID is a fail-loud error;
//     wrap as `dgraph: DeleteArtifact: validate: ...`.
//  3. Validate ref.Branch != "". Empty Branch is a fail-loud error per
//     [[fail-loud-always]]; an empty Branch would silently match all branches
//     in the DGraph scope filter.
//  4. nil-client guard — same partial-init contract as WriteEdge.
//  5. Lookup matching UIDs in the (artifact_id, branch) scope. If empty,
//     return wrapDeleteArtifactNotFound() so callers detect via
//     errors.Is(err, ports.ErrArtifactNotFound).
//  6. Cascade delete the bound UIDs via the standard dgo upsert-delete
//     mutation pattern (txn.Do with Query + Mutations[DeleteJson] + CommitNow).
//
// Live round-trip lookup + cascade delete are integration-tested in droplet
// 11_6 against a real DGraph; the unit-tested surface here exercises the
// closed-guard, empty-ArtifactID validation, and ErrArtifactNotFound sentinel
// wrap per AC A8.
//
// Authoritative source: SPEC §2.10 StoragePort.DeleteArtifact; SPEC §3.1.1
// ArtifactRef foundation key; SPEC §3.1.13 forward-only ingest does not
// prevent delete (delete tombstones rather than reverts).
func (a *Adapter) DeleteArtifact(ctx context.Context, ref core.ArtifactRef) error {
	if err := a.checkOpen(); err != nil {
		return err
	}
	if ref.ArtifactID == "" {
		return fmt.Errorf("dgraph: DeleteArtifact: validate: ArtifactID must be non-empty")
	}
	if ref.Branch == "" {
		return fmt.Errorf("dgraph: DeleteArtifact: validate: Branch must be non-empty")
	}
	if a.client == nil && a.txnFactory == nil {
		return fmt.Errorf("dgraph: DeleteArtifact: %w", errClientNotInitialized)
	}

	uids, err := a.lookupArtifactUIDs(ctx, ref)
	if err != nil {
		return fmt.Errorf("dgraph: DeleteArtifact: lookup: %w", err)
	}
	if len(uids) == 0 {
		return wrapDeleteArtifactNotFound()
	}

	if err := a.cascadeDeleteUIDs(ctx, uids); err != nil {
		return fmt.Errorf("dgraph: DeleteArtifact: mutate: %w", err)
	}
	return nil
}

// edgeJSONPayload mirrors the schema.dql Edge type (predicates declared at
// schema.dql:46-54 + type body at schema.dql:92-106) for json.Marshal. Field
// tags align with predicate names so DGraph maps each JSON key onto the
// indexed predicate without translation. dgraph.type uses []string per the
// dgo canonical pattern (matches the Person example in Context7 docs).
//
// algo_metadata and edge_metadata are encoded as JSON strings rather than
// nested objects so they fit the schema's `string` predicate declaration.
// Nil maps encode as the empty string ("") per AC A6 — NOT as JSON null,
// which the string predicate cannot represent.
//
// confidence_tier, edge_source_file, and edge_source_region project the new
// Edge.ConfidenceTier + Edge.Provenance fields per SPEC §4.1 + §6.7.8.
type edgeJSONPayload struct {
	// UID binds the row this payload updates. Empty → omitted → DGraph inserts
	// a fresh (blank) edge node; a concrete existing uid → DGraph updates that
	// row in place, the idempotent-upsert mechanism that stops re-ingest from
	// duplicating edges. omitempty is load-bearing: the first write of a tuple
	// has no existing uid and must NOT emit an empty "uid" key (DGraph rejects
	// an empty uid string).
	UID              string   `json:"uid,omitempty"`
	DgraphType       []string `json:"dgraph.type"`
	ArtifactID       string   `json:"artifact_id"`
	Branch           string   `json:"branch"`
	SourceNodeID     string   `json:"source_node_id"`
	TargetNodeID     string   `json:"target_node_id"`
	RelationKind     string   `json:"relation_kind"`
	AlgoProvenance   string   `json:"algo_provenance"`
	AlgoConfidence   float64  `json:"algo_confidence"`
	AlgoMetadata     string   `json:"algo_metadata"`
	EdgeMetadata     string   `json:"edge_metadata"`
	EdgeVersionStart int64    `json:"edge_version_start"`
	EdgeVersionEnd   int64    `json:"edge_version_end"`
	ConfidenceTier   string   `json:"confidence_tier,omitempty"`
	EdgeSourceFile   string   `json:"edge_source_file,omitempty"`
	EdgeSourceRegion string   `json:"edge_source_region,omitempty"`
}

// edgeToJSON marshals an Edge into the SetJson payload DGraph expects.
// Per AC A6:
//
//   - dgraph.type is set to "Edge" so type-filtered queries match the row.
//   - nil AlgoMetadata and nil Metadata maps encode as the empty string ("")
//     rather than JSON null; populated maps are serialized as JSON-encoded
//     strings so they fit the schema's string-typed metadata predicates.
//   - artifact_id and branch are sourced directly from e.ArtifactRef
//     (Edge.Validate has already enforced both non-empty per the R3
//     [[fail-loud-always]] rule — no separate ref parameter needed).
//   - confidence_tier projects e.ConfidenceTier directly as a string; the
//     schema declares this as an indexed @hash predicate per SPEC §4.1.
//   - edge_source_file and edge_source_region project e.Provenance fields
//     (non-empty for INFERRED edges, empty for EXTRACTED/AMBIGUOUS). The
//     schema declares these as indexed @hash (file) and string (region)
//     per SPEC §4.1 + §6.7.8.
//
// Forward-only enforcement is server-side in droplet_11_0's schema.dql + the
// upsert mutation issued from WriteEdge; this client-side helper does not
// gate version order.
//
// edgeToJSON delegates to edgeToJSONWithUID with an empty uid — the fresh-insert
// shape. WriteEdge calls edgeToJSONWithUID directly with the existing edge's uid
// (bound by lookupEdgeScope) so a re-ingest updates in place; the pure-function
// edgeToJSON form is retained for the projection-only unit tests.
func edgeToJSON(e ports.Edge) ([]byte, error) {
	return edgeToJSONWithUID(e, "")
}

// edgeToJSONWithUID marshals an Edge into the SetJson payload DGraph expects,
// binding uid for the idempotent upsert. uid == "" omits the key (blank-node
// insert); a concrete uid updates that row in place. Apart from the uid binding
// it is identical to edgeToJSON's projection contract (AC A6: nil maps → "",
// dgraph.type "Edge", scope from e.ArtifactRef).
func edgeToJSONWithUID(e ports.Edge, uid string) ([]byte, error) {
	algoMeta, err := encodeMetadataString(e.AlgoMetadata)
	if err != nil {
		return nil, fmt.Errorf("algo_metadata: %w", err)
	}
	edgeMeta, err := encodeMetadataString(e.Metadata)
	if err != nil {
		return nil, fmt.Errorf("edge_metadata: %w", err)
	}

	payload := edgeJSONPayload{
		UID:              uid,
		DgraphType:       []string{"Edge"},
		ArtifactID:       e.ArtifactRef.ArtifactID,
		Branch:           e.ArtifactRef.Branch,
		SourceNodeID:     e.SourceNodeID,
		TargetNodeID:     e.TargetNodeID,
		RelationKind:     e.RelationKind,
		AlgoProvenance:   e.AlgoProvenance,
		AlgoConfidence:   e.AlgoConfidence,
		AlgoMetadata:     algoMeta,
		EdgeMetadata:     edgeMeta,
		EdgeVersionStart: e.Version.Start,
		EdgeVersionEnd:   e.Version.End,
		ConfidenceTier:   string(e.ConfidenceTier),
		EdgeSourceFile:   e.Provenance.SourceFile,
		EdgeSourceRegion: e.Provenance.SourceRegion,
	}
	return json.Marshal(payload)
}

// encodeMetadataString renders the open-key metadata map as a JSON-encoded
// string predicate value. A nil or empty map renders as the empty string
// rather than the literal "null" — DQL string predicates cannot represent
// the JSON null token, and "absent" is encoded as "" per AC A6 + root
// DQL-D2 absorption.
func encodeMetadataString(m map[string]any) (string, error) {
	if len(m) == 0 {
		return "", nil
	}
	b, err := json.Marshal(m)
	if err != nil {
		return "", err
	}
	return string(b), nil
}

// lookupArtifactUIDs queries DGraph for every UID in the (artifact_id, branch)
// scope. Returns the slice of UID strings (possibly empty) and a non-nil
// error only on transport / parse failure. Used by DeleteArtifact to
// distinguish "no rows match — ErrArtifactNotFound" from "DGraph is broken".
//
// Live round-trip lives in droplet 11_6 integration tests; the no-Docker
// unit-test surface in this droplet reaches this helper only AFTER the
// empty-ArtifactID validation has been rejected.
func (a *Adapter) lookupArtifactUIDs(ctx context.Context, ref core.ArtifactRef) ([]string, error) {
	if a.client == nil && a.txnFactory == nil {
		return nil, errClientNotInitialized
	}

	const q = `query lookupArtifact($aid: string, $br: string) {
  rows(func: eq(artifact_id, $aid)) @filter(eq(branch, $br)) {
    uid
  }
}`
	txn := a.newTxn()
	defer func() { _ = txn.Discard(ctx) }()

	resp, err := txn.QueryWithVars(ctx, q, map[string]string{
		"$aid": ref.ArtifactID,
		"$br":  ref.Branch,
	})
	if err != nil {
		return nil, fmt.Errorf("query: %w", err)
	}

	var parsed struct {
		Rows []struct {
			UID string `json:"uid"`
		} `json:"rows"`
	}
	if len(resp.Json) > 0 {
		if err := json.Unmarshal(resp.Json, &parsed); err != nil {
			return nil, fmt.Errorf("parse: %w", err)
		}
	}
	if len(parsed.Rows) == 0 {
		return nil, nil
	}
	uids := make([]string, 0, len(parsed.Rows))
	for _, r := range parsed.Rows {
		if r.UID != "" {
			uids = append(uids, r.UID)
		}
	}
	return uids, nil
}

// cascadeDeleteUIDs issues a CommitNow delete mutation against the bound
// UIDs from lookupArtifactUIDs. Each UID becomes a `{ "uid": "<u>" }` entry
// in the DeleteJson payload, which removes the row and all its predicate
// values per the DGraph delete-by-uid semantics. Live round-trip lives in
// droplet 11_6.
func (a *Adapter) cascadeDeleteUIDs(ctx context.Context, uids []string) error {
	if a.client == nil && a.txnFactory == nil {
		return errClientNotInitialized
	}

	type deleteEntry struct {
		UID string `json:"uid"`
	}
	entries := make([]deleteEntry, 0, len(uids))
	for _, u := range uids {
		entries = append(entries, deleteEntry{UID: u})
	}
	pb, err := json.Marshal(entries)
	if err != nil {
		return fmt.Errorf("marshal: %w", err)
	}

	// Each retry attempt opens a FRESH transaction so that an aborted
	// CommitNow txn (single-use DGraph contract) does not poison retries.
	// The pb payload is computed once outside the closure (pure marshal).
	if err := mutateWithAbortRetry(ctx, func(mctx context.Context) error {
		txn := a.newTxn()
		defer func() { _ = txn.Discard(mctx) }()

		_, err := txn.Mutate(mctx, &api.Mutation{DeleteJson: pb, CommitNow: true})
		return err
	}); err != nil {
		return fmt.Errorf("mutate: %w", err)
	}
	return nil
}

// wrapDeleteArtifactNotFound returns the canonical not-found error for
// DeleteArtifact, wrapping ports.ErrArtifactNotFound with the
// `dgraph: DeleteArtifact:` stage prefix so callers can detect via
// errors.Is(err, ports.ErrArtifactNotFound) AND attribute the failing
// operation via string inspection per AC A7. Centralized so the wrap pattern
// stays consistent across the package.
func wrapDeleteArtifactNotFound() error {
	return fmt.Errorf("dgraph: DeleteArtifact: %w", ports.ErrArtifactNotFound)
}
