package dgraph

// This file declares the WriteNode and UpsertArtifact StoragePort method
// implementations on *Adapter, per droplet_11_2 of DROP_11.
//
// Both methods follow the SPEC §2.10 fail-loud invariant order:
//
//	1. checkOpen() — guard against post-close use (root CE-3 invariant).
//	2. Validate the input — fail-loud on invariant violations.
//	3. (WriteNode only) Forward-only check against the §3.1.13 invariant.
//	4. Marshal payload + issue the DGraph mutation through the dgo client.
//
// Live mutation paths require a real DGraph (testcontainers in droplet 11_6).
// Validation-failure and closed-adapter guard paths are exercised here without
// Docker so the validation contract stays under unit-test coverage.

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/dgraph-io/dgo/v250/protos/api"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// nodeDoc is the JSON shape the adapter marshals into DGraph for a single node.
// Field names match the predicates declared in schema.dql so DGraph maps each
// JSON key onto the corresponding indexed predicate without translation. The
// dgraph.type tag attaches the node to the schema's `type Node` declaration.
type nodeDoc struct {
	// UID binds the row this doc updates. Empty → omitted → DGraph inserts a
	// fresh (blank) node; a concrete existing uid → DGraph updates that row in
	// place, which is the idempotent-upsert mechanism behind WriteNode's
	// (artifact_id, branch, node_id) collapse. omitempty is load-bearing: the
	// first write of a triple has no existing uid and must NOT emit an empty
	// "uid" key (DGraph rejects an empty uid string).
	UID string `json:"uid,omitempty"`

	DType []string `json:"dgraph.type"`

	ArtifactID string `json:"artifact_id"`
	Branch     string `json:"branch"`
	NodeID     string `json:"node_id"`
	Kind       string `json:"kind"`

	VersionStart int64 `json:"version_start"`
	VersionEnd   int64 `json:"version_end"`

	Summary   string `json:"summary,omitempty"`
	Content   string `json:"content,omitempty"`
	Docstring string `json:"docstring,omitempty"`
	Language  string `json:"language,omitempty"`

	EnrichmentAlgoProvenance string `json:"enrichment_algo_provenance,omitempty"`
	EnrichmentAlgoVersion    string `json:"enrichment_algo_version,omitempty"`
	EnrichmentStatus         string `json:"enrichment_status,omitempty"`
	EnrichmentReviewDue      bool   `json:"enrichment_review_due,omitempty"`

	CreatedAt string `json:"created_at,omitempty"`
	UpdatedAt string `json:"updated_at,omitempty"`

	// Locator predicates — from Position + file context (drop_020).
	// Position fields are *int pointers so we can emit explicit presence signals:
	// a non-nil &core.Position{} round-trips as non-nil (even if all-zero);
	// nil Position → all six pointers nil → omitted by JSON marshaling.
	StartByte    *int   `json:"start_byte,omitempty"`
	EndByte      *int   `json:"end_byte,omitempty"`
	StartLine    *int   `json:"start_line,omitempty"`
	EndLine      *int   `json:"end_line,omitempty"`
	StartCol     *int   `json:"start_col,omitempty"`
	EndCol       *int   `json:"end_col,omitempty"`
	FilePath     string `json:"file_path,omitempty"`
	RegionHash   string `json:"region_hash,omitempty"`
	FileRawHash  string `json:"file_raw_hash,omitempty"`
	FileNormHash string `json:"file_norm_hash,omitempty"`

	// Code + signature predicates.
	Signature  string `json:"signature,omitempty"`
	Visibility string `json:"visibility,omitempty"`

	// Extension predicates — only one *Ext family is populated per node.
	PackageImportPath string `json:"package_import_path,omitempty"`
	LanguageID        string `json:"language_id,omitempty"`
	HeadingLevel      int    `json:"heading_level,omitempty"`
	PageIndex         int    `json:"page_index,omitempty"`
	Slug              string `json:"slug,omitempty"`
	Domain            string `json:"domain,omitempty"`
	DOI               string `json:"doi,omitempty"`
	PublicationYear   int    `json:"publication_year,omitempty"`

	// dep.* extension predicates (dependency manifest/lockfile nodes, per
	// Hylla vuln-JOIN differentiator). Populated only for dep.* nodes; nil /
	// empty string for all other node families — omitempty drops them from the
	// DGraph mutation so they do not pollute non-dep rows.
	DepName      string `json:"dep_name,omitempty"`
	DepVersion   string `json:"dep_version,omitempty"`
	DepSurface   string `json:"dep_surface,omitempty"`
	DepEcosystem string `json:"dep_ecosystem,omitempty"`

	// Content-addressed binary refs (SPEC §6.6.6). Each is a JSON-encoded
	// ports.BlobRef string ("" when the source pointer is nil). RawBlob is the
	// universal NodeCore.RawBlob; PageImage is the DocNodeExt.PageImage.
	RawBlob   string `json:"raw_blob,omitempty"`
	PageImage string `json:"page_image,omitempty"`
}

// artifactDoc is the JSON shape the adapter marshals into DGraph for an artifact
// metadata row. Field names align with schema.dql's Artifact type. The uid is
// set to a stable upsert variable (`uid(v)`) so the conditional mutation either
// updates the existing row or inserts a fresh one keyed by (artifact_id, branch).
type artifactDoc struct {
	UID   string   `json:"uid"`
	DType []string `json:"dgraph.type"`

	ArtifactID string `json:"artifact_id"`
	Branch     string `json:"branch"`

	SourceURL           string `json:"source_url,omitempty"`
	IngestTimestamp     string `json:"ingest_timestamp,omitempty"`
	ContentHash         string `json:"content_hash,omitempty"`
	ArtifactDescription string `json:"artifact_description,omitempty"`
}

// WriteNode writes a single node to the DGraph store as an IDEMPOTENT UPSERT
// keyed on the (artifact_id, branch, node_id) triple (SPEC §3.1.1 foundation
// key). A repeat write of the same triple UPDATES the existing row in place
// rather than inserting a duplicate — load-bearing for §4.10 global concept
// identity, where two artifacts expressing the same concept slug must collapse
// into ONE corpus node (Q2).
//
// Execution order (per SPEC §2.10 fail-loud invariants):
//
//  1. a.checkOpen() — guard against use after Close. Returns errClosed verbatim
//     without wrapping (caller uses errors.Is to detect).
//  2. node.Core.Validate(&node) — wrapped as "dgraph: WriteNode: validate: %w".
//     No mutation is issued on validation failure.
//  3. Inside mutateWithAbortRetry: open a FRESH transaction per attempt via
//     a.newTxn() + defer Discard; run a SINGLE pre-mutate lookup that fetches
//     BOTH the existing row's uid AND its version_start for the triple; run the
//     forward-only version check (reject a version_start rewind); then commit a
//     SetJson mutation whose uid is the existing row's uid (update in place) or
//     blank (fresh insert) via api.Mutation{SetJson, CommitNow: true}.
//
// Idempotency mechanism: a plain blank-node SetJson always inserts, so two
// writes of one triple yield two rows. Binding the existing row's CONCRETE uid
// onto the doc turns the repeat write into an in-place update (the dgo canonical
// "set with explicit uid" form), collapsing the two writes into one physical
// row. The lookup + mutation share the same per-attempt txn so a racing writer
// cannot slip a row between the read and the set; a CommitNow txn is single-use,
// so the fresh-per-attempt discipline keeps abort-retries correct.
func (a *Adapter) WriteNode(ctx context.Context, node ports.Node) error {
	if err := a.checkOpen(); err != nil {
		return err
	}
	if err := node.Core.Validate(&node); err != nil {
		return fmt.Errorf("dgraph: WriteNode: validate: %w", err)
	}
	if a.client == nil && a.txnFactory == nil {
		return fmt.Errorf("dgraph: WriteNode: %w", errClientNotInitialized)
	}

	// Each retry attempt opens a FRESH transaction so that an aborted txn
	// (DGraph single-use CommitNow contract) does not poison subsequent
	// retries. The uid+forward-only lookup and the Mutate share the same
	// fresh txn per attempt so optimistic-concurrency conflict detection is
	// correct on every attempt — and the uid bound from the lookup makes the
	// write an in-place update rather than a duplicating insert.
	if err := mutateWithAbortRetry(ctx, func(mctx context.Context) error {
		txn := a.newTxn()
		defer func() { _ = txn.Discard(mctx) }()

		uid, err := a.lookupNodeUpsert(mctx, txn, node.Core)
		if err != nil {
			return fmt.Errorf("dgraph: WriteNode: %w", err)
		}

		// Build + marshal the doc INSIDE the closure so the uid bound by the
		// per-attempt lookup is stamped onto the row written this attempt. uid
		// is "" on a fresh insert (blank node) and the existing row's uid on an
		// update (in-place collapse).
		doc := buildNodeDoc(node)
		doc.UID = uid
		pb, err := json.Marshal(doc)
		if err != nil {
			return fmt.Errorf("dgraph: WriteNode: marshal: %w", err)
		}

		_, err = txn.Mutate(mctx, &api.Mutation{SetJson: pb, CommitNow: true})
		return err
	}); err != nil {
		return fmt.Errorf("dgraph: WriteNode: mutate: %w", err)
	}
	return nil
}

// lookupNodeUpsert issues a SINGLE pre-mutate DQL query that fetches both the
// uid and version_start of any CURRENT Node row for the (artifact_id, branch,
// node_id) triple, enforces the §3.1.13 forward-only invariant (rejecting a
// write whose version_start would REWIND the existing row), and returns the
// existing row's uid so WriteNode can bind it for an in-place update.
//
// Returns:
//   - uid: the existing row's uid (""  when no row matches → fresh insert path).
//   - error: a transport/parse failure wraps as "query forward-only: ..."; a
//     rewinding write returns the "forward-only violation" error carrying both
//     versions and the artifact ref / node id.
//
// One query serves both the forward-only check and the upsert-uid binding so
// WriteNode issues exactly ONE QueryWithVars per attempt — the read and the
// subsequent Mutate run in the same txn, closing the check-then-set race.
func (a *Adapter) lookupNodeUpsert(ctx context.Context, txn dgraphTxn, nc ports.NodeCore) (string, error) {
	query := `query forwardOnly($aid: string, $br: string, $nid: string) {
  rows(func: eq(artifact_id, $aid)) @filter(eq(branch, $br) AND eq(node_id, $nid) AND type(Node)) {
    uid
    version_start
  }
}`
	resp, err := txn.QueryWithVars(ctx, query, map[string]string{
		"$aid": nc.ArtifactRef.ArtifactID,
		"$br":  nc.ArtifactRef.Branch,
		"$nid": nc.ID,
	})
	if err != nil {
		return "", fmt.Errorf("query forward-only: %w", err)
	}

	var parsed struct {
		Rows []struct {
			UID          string `json:"uid"`
			VersionStart int64  `json:"version_start"`
		} `json:"rows"`
	}
	if len(resp.Json) > 0 {
		if err := json.Unmarshal(resp.Json, &parsed); err != nil {
			return "", fmt.Errorf("parse forward-only response: %w", err)
		}
	}

	var uid string
	for _, row := range parsed.Rows {
		if nc.Version.Start < row.VersionStart {
			return "", fmt.Errorf(
				"forward-only violation: incoming version_start %d < current %d for %s/%s",
				nc.Version.Start, row.VersionStart, nc.ArtifactRef.String(), nc.ID,
			)
		}
		if uid == "" {
			uid = row.UID
		}
	}
	return uid, nil
}

// UpsertArtifact creates or updates the artifact metadata row keyed by
// (artifact_id, branch) per SPEC §3.1.1 ArtifactRef foundation key.
//
// Execution order:
//
//  1. a.checkOpen() — guard against use after Close.
//  2. Validate ref.ArtifactID != "". Empty ArtifactID is a fail-loud error per
//     §2.10 invariants; the adapter never silently coerces a missing ID into a
//     default. Wrapped as "dgraph: UpsertArtifact: validate: ...".
//  3. Issue a DGraph upsert: query binds variable `v` to any existing
//     Artifact row whose artifact_id + branch match, then a conditional set
//     mutation writes the new metadata under that uid (insert when v is empty,
//     update otherwise). The mutation runs via txn.Do(ctx, &api.Request{...})
//     with CommitNow: true.
//
// The upsert query + mutation share the same Request so the (artifact_id,
// branch) lookup and the write are atomic against concurrent writers.
func (a *Adapter) UpsertArtifact(ctx context.Context, ref core.ArtifactRef, meta ports.ArtifactMeta) error {
	if err := a.checkOpen(); err != nil {
		return err
	}
	if ref.ArtifactID == "" {
		return fmt.Errorf("dgraph: UpsertArtifact: validate: ArtifactRef.ArtifactID must be non-empty")
	}
	if a.client == nil && a.txnFactory == nil {
		return fmt.Errorf("dgraph: UpsertArtifact: %w", errClientNotInitialized)
	}

	req, err := buildUpsertRequest(ref, meta)
	if err != nil {
		return fmt.Errorf("dgraph: UpsertArtifact: %w", err)
	}

	// Each retry attempt opens a FRESH transaction. The upsert request
	// (query + conditional mutation) runs via txn.Do inside the closure so
	// each attempt sees a live txn — a CommitNow txn is single-use and
	// cannot be retried after an abort.
	if err := mutateWithAbortRetry(ctx, func(mctx context.Context) error {
		txn := a.newTxn()
		defer func() { _ = txn.Discard(mctx) }()

		_, err := txn.Do(mctx, req)
		return err
	}); err != nil {
		return fmt.Errorf("dgraph: UpsertArtifact: do: %w", err)
	}
	return nil
}

// DeleteNodesByFilePath deletes all current Node rows whose file_path is in the
// supplied set, scoped to (artifact_id, branch). It is the incremental-re-ingest
// eviction primitive per SPEC §3.1.13: stale nodes for a changed/removed file
// are purged before the file's fresh nodes are re-written.
//
// Execution order (per SPEC §2.10 fail-loud invariants):
//
//  1. checkOpen() — guard against post-close use (root CE-3 invariant).
//  2. Empty filePaths → no-op (return nil): nothing to evict; an unscoped wipe
//     is never implied by an empty set.
//  3. Validate ref.ArtifactID != "" — an unscoped delete is a fail-loud error,
//     never a silent project-wide purge per §1.1.16.
//  4. Query Node UIDs matching (artifact_id, branch) AND file_path ∈ set,
//     FILTERED BY type(Node). The type(Node) filter is load-bearing: file_path
//     is a schema-global predicate in DGraph and Edge provenance rows may carry
//     it, so an unfiltered eq(file_path) match would cascade-delete edges. The
//     filter scopes the purge to nodes alone (mirrors lookupArtifactUIDs's
//     type-qualified pattern).
//  5. cascadeDeleteUIDs — delete the matched UID rows.
//
// The query binds one $fpN variable per path so DGraph resolves the hash index
// (@index(hash) on file_path) for each path rather than scanning.
func (a *Adapter) DeleteNodesByFilePath(ctx context.Context, ref core.ArtifactRef, filePaths []string) error {
	if err := a.checkOpen(); err != nil {
		return err
	}
	if len(filePaths) == 0 {
		return nil
	}
	if ref.ArtifactID == "" {
		return fmt.Errorf("dgraph: DeleteNodesByFilePath: validate: ArtifactRef.ArtifactID must be non-empty")
	}
	if a.client == nil && a.txnFactory == nil {
		return fmt.Errorf("dgraph: DeleteNodesByFilePath: %w", errClientNotInitialized)
	}

	uids, err := a.lookupNodeUIDsByFilePath(ctx, ref, filePaths)
	if err != nil {
		return fmt.Errorf("dgraph: DeleteNodesByFilePath: %w", err)
	}
	if len(uids) == 0 {
		// No matching nodes — nothing to delete. Not an error: re-ingesting a
		// file that was never stored (or already evicted) is a valid no-op.
		return nil
	}
	if err := a.cascadeDeleteUIDs(ctx, uids); err != nil {
		return fmt.Errorf("dgraph: DeleteNodesByFilePath: %w", err)
	}
	return nil
}

// lookupNodeUIDsByFilePath returns the UIDs of CURRENT Node rows whose
// file_path is in filePaths, scoped to (artifact_id, branch). "Current" is
// enforced by eq(version_end, <OpenVersionEnd>), which excludes historical
// rows that have already been superseded — preventing a re-ingest from
// cascade-deleting rows whose version window has already closed, should the
// system ever accumulate bi-temporal history.
//
// The type(Node) filter is a belt-and-suspenders guard: file_path is a
// schema-global predicate in DGraph, but the edge_source_file predicate (not
// file_path) is what Edge rows carry for provenance (schema.dql ~line 73).
// Edge rows do not match eq(file_path, …) queries in practice, so the
// type(Node) clause's collateral-delete protection is principally future-proof
// rather than load-bearing today; it mirrors the type-qualified pattern used
// throughout the adapter for consistency.
//
// One $fpN variable is bound per path; the @filter ORs the per-path equality
// checks so a single query resolves the whole set against the file_path hash
// index.
func (a *Adapter) lookupNodeUIDsByFilePath(ctx context.Context, ref core.ArtifactRef, filePaths []string) ([]string, error) {
	if a.client == nil && a.txnFactory == nil {
		return nil, errClientNotInitialized
	}

	// Build the parameterized query: $aid + $br plus one $fpN per path. The
	// file_path OR-group is wrapped in parens so it AND-combines with the
	// scope + type filters rather than binding loosely.
	params := []string{"$aid: string", "$br: string"}
	vars := map[string]string{
		"$aid": ref.ArtifactID,
		"$br":  ref.Branch,
	}
	fpClauses := make([]string, 0, len(filePaths))
	for i, fp := range filePaths {
		name := fmt.Sprintf("$fp%d", i)
		params = append(params, name+": string")
		vars[name] = fp
		fpClauses = append(fpClauses, fmt.Sprintf("eq(file_path, %s)", name))
	}

	q := fmt.Sprintf(`query lookupNodesByFilePath(%s) {
  rows(func: eq(artifact_id, $aid)) @filter(eq(branch, $br) AND eq(version_end, %d) AND type(Node) AND (%s)) {
    uid
  }
}`, strings.Join(params, ", "), core.OpenVersionEnd, strings.Join(fpClauses, " OR "))

	txn := a.newTxn()
	defer func() { _ = txn.Discard(ctx) }()

	resp, err := txn.QueryWithVars(ctx, q, vars)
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
	uids := make([]string, 0, len(parsed.Rows))
	for _, r := range parsed.Rows {
		if r.UID != "" {
			uids = append(uids, r.UID)
		}
	}
	return uids, nil
}

// buildUpsertRequest constructs the api.Request that drives the artifact
// upsert: a DQL query binds variable `v` to any existing Artifact row matching
// (artifact_id, branch), and the JSON set-mutation targets `uid(v)` so the
// row is either updated in place or inserted fresh. Pure function — no client,
// no network — so the request shape can be unit-tested independently.
func buildUpsertRequest(ref core.ArtifactRef, meta ports.ArtifactMeta) (*api.Request, error) {
	query := `query withRef($aid: string, $br: string) {
  v as var(func: eq(artifact_id, $aid)) @filter(eq(branch, $br) AND type(Artifact))
}`

	doc := artifactDoc{
		UID:                 "uid(v)",
		DType:               []string{"Artifact"},
		ArtifactID:          ref.ArtifactID,
		Branch:              ref.Branch,
		SourceURL:           meta.SourceURL,
		ContentHash:         meta.ContentHash,
		ArtifactDescription: meta.Description,
	}
	if !meta.IngestTimestamp.IsZero() {
		doc.IngestTimestamp = meta.IngestTimestamp.UTC().Format("2006-01-02T15:04:05Z07:00")
	}

	pb, err := json.Marshal(doc)
	if err != nil {
		return nil, fmt.Errorf("marshal: %w", err)
	}

	return &api.Request{
		Query:     query,
		Vars:      map[string]string{"$aid": ref.ArtifactID, "$br": ref.Branch},
		Mutations: []*api.Mutation{{SetJson: pb}},
		CommitNow: true,
	}, nil
}

// enforceForwardOnly is the standalone §3.1.13 forward-only PRIMITIVE: it
// queries the current version_start for the (artifact_id, branch, node_id)
// triple and returns a "forward-only violation" error when the incoming
// Version.Start would rewind the row. Per SPEC §3.1.13 writes must be
// monotonically increasing in version_start; the adapter rejects rewinding
// writes rather than silently overwriting them.
//
// When no existing row matches the triple the query returns an empty result
// and the write proceeds as a fresh insert.
//
// WriteNode does NOT call this directly — it uses lookupNodeUpsert, which folds
// the same forward-only check into the SINGLE query that also fetches the
// existing uid for the in-place upsert (so WriteNode issues exactly one
// QueryWithVars per attempt). enforceForwardOnly is retained as the isolated,
// directly-tested expression of the invariant.
func (a *Adapter) enforceForwardOnly(ctx context.Context, txn dgraphTxn, nc ports.NodeCore) error {
	query := `query forwardOnly($aid: string, $br: string, $nid: string) {
  rows(func: eq(artifact_id, $aid)) @filter(eq(branch, $br) AND eq(node_id, $nid) AND type(Node)) {
    version_start
  }
}`
	resp, err := txn.QueryWithVars(ctx, query, map[string]string{
		"$aid": nc.ArtifactRef.ArtifactID,
		"$br":  nc.ArtifactRef.Branch,
		"$nid": nc.ID,
	})
	if err != nil {
		return fmt.Errorf("query forward-only: %w", err)
	}

	var parsed struct {
		Rows []struct {
			VersionStart int64 `json:"version_start"`
		} `json:"rows"`
	}
	if len(resp.Json) > 0 {
		if err := json.Unmarshal(resp.Json, &parsed); err != nil {
			return fmt.Errorf("parse forward-only response: %w", err)
		}
	}
	for _, row := range parsed.Rows {
		if nc.Version.Start < row.VersionStart {
			return fmt.Errorf(
				"forward-only violation: incoming version_start %d < current %d for %s/%s",
				nc.Version.Start, row.VersionStart, nc.ArtifactRef.String(), nc.ID,
			)
		}
	}
	return nil
}

// dgraphTxn is the minimal sub-interface of *dgo.Txn that the WriteNode +
// UpsertArtifact paths rely on. Declared here so the adapter can swap the
// concrete factory (Adapter.newTxn) in unit tests without touching the
// production *dgo.Txn type. *dgo.Txn satisfies this interface directly via
// its public methods.
type dgraphTxn interface {
	// QueryWithVars runs a DQL query with named string substitutions and
	// returns the JSON-encoded response. Used by enforceForwardOnly.
	QueryWithVars(ctx context.Context, q string, vars map[string]string) (*api.Response, error)

	// Mutate commits a single api.Mutation (typically with CommitNow: true)
	// and returns the assigned-uids response.
	Mutate(ctx context.Context, mu *api.Mutation) (*api.Response, error)

	// Do executes a combined query+mutation request — the canonical DGraph
	// upsert shape. Returns the response carrying any assigned uids.
	Do(ctx context.Context, req *api.Request) (*api.Response, error)

	// Discard rolls back the transaction. Always called via defer; the dgo
	// implementation is idempotent and safe to invoke after CommitNow.
	Discard(ctx context.Context) error
}

// newTxn constructs a dgraphTxn for the current Adapter, defaulting to the
// dgo client's NewTxn. Tests override Adapter.txnFactory to inject a fake
// implementation so the live-mutation paths can be exercised without Docker.
func (a *Adapter) newTxn() dgraphTxn {
	if a.txnFactory != nil {
		return a.txnFactory()
	}
	return a.client.NewTxn()
}

// buildNodeDoc projects a ports.Node into the JSON shape DGraph expects per
// schema.dql. Extension fields are populated from whichever *Ext pointer is
// non-nil; NodeCore.Validate already ensured exactly one matches the Kind
// prefix, so we can branch on non-nil pointers safely.
func buildNodeDoc(n ports.Node) nodeDoc {
	doc := nodeDoc{
		DType:                    []string{"Node"},
		ArtifactID:               n.Core.ArtifactRef.ArtifactID,
		Branch:                   n.Core.ArtifactRef.Branch,
		NodeID:                   n.Core.ID,
		Kind:                     n.Core.Kind,
		VersionStart:             n.Core.Version.Start,
		VersionEnd:               n.Core.Version.End,
		Summary:                  n.Core.Summary,
		Content:                  n.Core.Content,
		Docstring:                n.Core.Docstring,
		Language:                 n.Core.Language,
		EnrichmentAlgoProvenance: n.Core.EnrichmentAlgoProvenance,
		EnrichmentAlgoVersion:    n.Core.EnrichmentAlgoVersion,
		EnrichmentStatus:         n.Core.EnrichmentStatus,
		EnrichmentReviewDue:      n.Core.EnrichmentReviewDue,
	}
	if !n.Core.CreatedAt.IsZero() {
		doc.CreatedAt = n.Core.CreatedAt.UTC().Format("2006-01-02T15:04:05Z07:00")
	}
	if !n.Core.UpdatedAt.IsZero() {
		doc.UpdatedAt = n.Core.UpdatedAt.UTC().Format("2006-01-02T15:04:05Z07:00")
	}

	// Project locator predicates from Position and file context (drop_020).
	// Position presence is signaled by non-nil pointers: when Position != nil,
	// set each pointer to the corresponding int value (even if all-zero).
	// When Position is nil, leave all six pointers nil so JSON omits them.
	if n.Core.Position != nil {
		doc.StartByte = &n.Core.Position.StartByte
		doc.EndByte = &n.Core.Position.EndByte
		doc.StartLine = &n.Core.Position.StartLine
		doc.EndLine = &n.Core.Position.EndLine
		doc.StartCol = &n.Core.Position.StartCol
		doc.EndCol = &n.Core.Position.EndCol
	}
	doc.FilePath = n.Core.FilePath
	doc.RegionHash = n.Core.RegionHash
	doc.FileRawHash = n.Core.FileRawHash
	doc.FileNormHash = n.Core.FileNormHash

	// Universal content-addressed raw-blob ref (SPEC §6.6.6). Encoded as a
	// JSON string so the node carries only the ref; "" when nil.
	doc.RawBlob = encodeBlobRef(n.Core.RawBlob)

	// Project signature + visibility from CodeExt when present.
	if n.CodeExt != nil {
		doc.Signature = n.CodeExt.Signature
		doc.Visibility = n.CodeExt.Visibility
	}

	switch {
	case n.CodeExt != nil:
		doc.PackageImportPath = n.CodeExt.PackageImportPath
		doc.LanguageID = n.CodeExt.LanguageID
	case n.DocExt != nil:
		doc.HeadingLevel = n.DocExt.HeadingLevel
		doc.PageIndex = n.DocExt.PageIndex
		doc.PageImage = encodeBlobRef(n.DocExt.PageImage)
	case n.ConceptExt != nil:
		doc.Slug = n.ConceptExt.Slug
		doc.Domain = n.ConceptExt.Domain
	case n.PaperExt != nil:
		doc.DOI = n.PaperExt.DOI
		doc.PublicationYear = n.PaperExt.PublicationYear
	case n.DepExt != nil:
		// Persist the dep.* extension predicates so DepDrift can JOIN
		// manifest vs lock dep nodes server-side by (dep_name, dep_surface).
		doc.DepName = n.DepExt.Name
		doc.DepVersion = n.DepExt.Version
		doc.DepSurface = n.DepExt.Surface
		doc.DepEcosystem = n.DepExt.Ecosystem
	}
	return doc
}

// encodeBlobRef serializes a *ports.BlobRef into the JSON-string predicate form
// stored in DGraph (raw_blob / page_image). A nil ref encodes to "" — the
// "absent" sentinel so omitempty drops the predicate entirely. The bytes never
// live in DGraph; only this ref does (SPEC §6.6.6). json.Marshal on a small
// fixed struct cannot fail, so the error is intentionally discarded with a
// why-comment per the never-swallow rule.
func encodeBlobRef(ref *ports.BlobRef) string {
	if ref == nil {
		return ""
	}
	b, _ := json.Marshal(ref) // marshaling a fixed-shape struct never errors
	return string(b)
}

// decodeBlobRef is the inverse of encodeBlobRef: it parses a JSON-string
// predicate back into a *ports.BlobRef. The empty string (the "absent"
// encoding) decodes to nil — NOT an empty non-nil ref — so a round-tripped node
// with no blob equals the original DTO's nil pointer. A non-empty string that
// is not valid JSON is a fail-loud error rather than a silently-dropped field.
func decodeBlobRef(s string) (*ports.BlobRef, error) {
	if s == "" {
		return nil, nil
	}
	var ref ports.BlobRef
	if err := json.Unmarshal([]byte(s), &ref); err != nil {
		return nil, fmt.Errorf("decode blob ref %q: %w", s, err)
	}
	return &ref, nil
}
