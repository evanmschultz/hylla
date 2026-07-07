// Package dgraph — artifact.go declares the ReadArtifact StoragePort method
// on *Adapter, implementing the read path for artifact metadata rows keyed by
// (artifact_id, branch) per SPEC §3.1.1 ArtifactRef foundation key.
//
// ReadArtifact follows the same read-side shape as ReadNode in query.go:
//
//   - checkOpen() FIRST per the closed-flag contract (root CE-3 invariant).
//   - Fail-loud validation of both ArtifactID and Branch before any I/O.
//   - Nil-client guard symmetric with ReadNode + DeleteArtifact.
//   - Read-only DQL transaction via newReadTxn() (deferred Discard).
//   - Server-side filter eq(artifact_id, $aid) @filter(eq(branch, $br) AND
//     type(Artifact)) — no client-side post-filter.
//   - Miss returns ports.ErrArtifactNotFound wrapped with the stage prefix so
//     errors.Is(err, ports.ErrArtifactNotFound) succeeds.
//   - IngestTimestamp is parsed from RFC3339; an empty string maps to the zero
//     time.Time rather than a parse error (omitempty rows written before an
//     ingest timestamp was set).
//
// Authoritative source: SPEC §2.10 StoragePort.ReadArtifact; §3.1.1 ArtifactRef
// as foundation key; droplet_16_2 acceptance criteria A1-A6.
package dgraph

import (
	"context"
	"encoding/json"
	"fmt"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// artifactReadRow is the JSON shape returned by the readArtifact DQL query.
// Field names match schema.dql's Artifact predicate names (snake_case) so
// DGraph maps each JSON key onto the stored predicate without translation.
// Kept private and scoped to this file; the write-side shape (artifactDoc with
// uid + dgraph.type) is owned by node.go.
type artifactReadRow struct {
	SourceURL           string `json:"source_url"`
	IngestTimestamp     string `json:"ingest_timestamp"`
	ContentHash         string `json:"content_hash"`
	ArtifactDescription string `json:"artifact_description"`
}

// ReadArtifact reads the metadata record for the artifact identified by ref.
// Returns (ArtifactMeta, nil) when the artifact exists. Returns a wrapped
// ports.ErrArtifactNotFound when the artifact is absent — never
// (ArtifactMeta{}, nil) on a miss per the SPEC §2.10 fail-loud invariant.
//
// Execution order (per AC A2 + root CE-3 ordering invariant):
//
//  1. a.checkOpen() — closed-adapter fast-path. Returns errClosed verbatim.
//  2. Validate ref.ArtifactID != "". Empty ArtifactID is a fail-loud error;
//     wrapped as "dgraph: ReadArtifact: validate: ...".
//  3. Validate ref.Branch != "". Empty Branch would silently match all branches
//     in the DGraph scope filter per the [[fail-loud-always]] invariant; wrapped
//     as "dgraph: ReadArtifact: validate: ...".
//  4. Nil-client guard — symmetric with ReadNode / DeleteArtifact. A zero-value
//     *Adapter{} passes checkOpen but has a.client == nil; without this guard
//     the subsequent NewReadOnlyTxn call panics rather than failing loud.
//  5. DQL query via newReadTxn() (deferred Discard). Server-side filter:
//     eq(artifact_id, $aid) @filter(eq(branch, $br) AND type(Artifact)).
//  6. Unmarshal + decode: zero rows → wrapped ErrArtifactNotFound; one row →
//     mapped ports.ArtifactMeta with RFC3339 IngestTimestamp parse.
//
// All non-validation errors wrap with `dgraph: ReadArtifact: <stage>:` for
// readable error chains. Validation errors wrap with
// `dgraph: ReadArtifact: validate:`.
func (a *Adapter) ReadArtifact(ctx context.Context, ref core.ArtifactRef) (ports.ArtifactMeta, error) {
	if err := a.checkOpen(); err != nil {
		return ports.ArtifactMeta{}, err
	}
	if ref.ArtifactID == "" {
		return ports.ArtifactMeta{}, fmt.Errorf("dgraph: ReadArtifact: validate: ArtifactID must be non-empty")
	}
	if ref.Branch == "" {
		return ports.ArtifactMeta{}, fmt.Errorf("dgraph: ReadArtifact: validate: Branch must be non-empty")
	}
	// Nil-client guard — symmetric with ReadNode per the QA-falsification CE-1
	// finding (2026-05-22). A zero-value *Adapter{} passes checkOpen but has
	// a.client == nil; without this guard the next line's NewReadOnlyTxn panics
	// rather than failing loud.
	if a.client == nil && a.readTxnFactory == nil {
		return ports.ArtifactMeta{}, fmt.Errorf("dgraph: ReadArtifact: %w", errClientNotInitialized)
	}

	const dql = `
query readArtifact($aid: string, $br: string) {
  rows(func: eq(artifact_id, $aid)) @filter(eq(branch, $br) AND type(Artifact)) {
    source_url
    ingest_timestamp
    content_hash
    artifact_description
  }
}`
	vars := map[string]string{
		"$aid": ref.ArtifactID,
		"$br":  ref.Branch,
	}

	txn := a.newReadTxn()
	defer txn.Discard(ctx)

	resp, err := txn.QueryWithVars(ctx, dql, vars)
	if err != nil {
		return ports.ArtifactMeta{}, fmt.Errorf("dgraph: ReadArtifact: query: %w", err)
	}

	var envelope struct {
		Rows []artifactReadRow `json:"rows"`
	}
	if err := json.Unmarshal(resp.Json, &envelope); err != nil {
		return ports.ArtifactMeta{}, fmt.Errorf("dgraph: ReadArtifact: decode: %w", err)
	}
	if len(envelope.Rows) == 0 {
		return ports.ArtifactMeta{}, fmt.Errorf("dgraph: ReadArtifact: %w", ports.ErrArtifactNotFound)
	}

	return rowToArtifactMeta(envelope.Rows[0]), nil
}

// rowToArtifactMeta maps an artifactReadRow into ports.ArtifactMeta. The
// IngestTimestamp field is parsed from RFC3339; an empty string maps to the
// zero time.Time rather than a parse error, consistent with UpsertArtifact's
// omitempty behavior (rows written without a timestamp remain valid artifact
// records). The artifact_description predicate maps to Description per the
// artifactDoc write-side field name convention from node.go.
func rowToArtifactMeta(r artifactReadRow) ports.ArtifactMeta {
	meta := ports.ArtifactMeta{
		SourceURL:   r.SourceURL,
		ContentHash: r.ContentHash,
		Description: r.ArtifactDescription,
	}
	if r.IngestTimestamp != "" {
		if ts, err := time.Parse("2006-01-02T15:04:05Z07:00", r.IngestTimestamp); err == nil {
			meta.IngestTimestamp = ts
		}
		// Intentionally silent on parse failure: a corrupt timestamp field
		// in an otherwise-valid artifact row should not prevent the caller
		// from seeing the rest of the metadata. The caller can detect a zero
		// IngestTimestamp as "not set". This matches the deferred-policy
		// stance in jsonToNode from query.go.
	}
	return meta
}

// newReadTxn constructs a read-only dgraphTxn for the current Adapter,
// defaulting to the dgo client's NewReadOnlyTxn. Tests override
// Adapter.readTxnFactory to inject a fake implementation so the read-path
// can be exercised without Docker. Symmetric with newTxn (write-side) in
// node.go.
func (a *Adapter) newReadTxn() dgraphTxn {
	if a.readTxnFactory != nil {
		return a.readTxnFactory()
	}
	return a.client.NewReadOnlyTxn()
}
