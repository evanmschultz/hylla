package dgraph

import (
	"context"
	"encoding/json"
	"errors"
	"strings"
	"testing"

	"github.com/dgraph-io/dgo/v250/protos/api"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// makeValidEdge returns an Edge that passes Edge.Validate, useful as a
// baseline for tests that mutate one field to produce a specific validation
// violation. Co-located with edge_test.go so the test file is self-contained.
//
// Per droplet_11_3 R3 (2026-05-22) AC A10 + A11 the baseline edge MUST
// populate ArtifactRef with a deterministic default scope — Edge.Validate
// now rejects edges with empty ArtifactID or empty Branch per
// [[fail-loud-always]], so a baseline that omits ArtifactRef would never
// reach the post-validate code paths the live-path tests exercise.
//
// Per droplet_45_2a, ConfidenceTier is required and must be one of the three
// defined constants (EXTRACTED, INFERRED, AMBIGUOUS); we default to EXTRACTED
// for baseline valid edges.
func makeValidEdge() ports.Edge {
	return ports.Edge{
		SourceNodeID:   "src",
		TargetNodeID:   "tgt",
		RelationKind:   "implements",
		AlgoProvenance: "test@v1",
		AlgoConfidence: 1.0,
		ArtifactRef: core.ArtifactRef{
			ArtifactID: "github.com/example/repo",
			Branch:     "main",
		},
		Version: core.Version{
			Start: 1,
			End:   core.OpenVersionEnd,
		},
		ConfidenceTier: ports.EXTRACTED,
	}
}

// TestWriteEdge_ClosedAdapter_ReturnsErrClosedBeforeValidate verifies AC A2 +
// the root CE-3 ordering invariant: checkOpen() runs as the FIRST executable
// line, returning errClosed before any edge validation logic executes. The
// edge value is intentionally invalid (empty SourceNodeID) so that if
// validation ran first we would observe a validation-shaped error rather
// than errClosed.
func TestWriteEdge_ClosedAdapter_ReturnsErrClosedBeforeValidate(t *testing.T) {
	t.Parallel()

	a := &Adapter{}
	a.closed.Store(true)

	// Intentionally invalid: validation would fail on SourceNodeID if it ran.
	bad := ports.Edge{}

	err := a.WriteEdge(context.Background(), bad)
	if err == nil {
		t.Fatal("expected error from WriteEdge on closed adapter, got nil")
	}
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errors.Is(err, errClosed); got %v", err)
	}
}

// TestWriteEdge_NilReceiver_ReturnsErrClosed verifies the nil-receiver branch
// of checkOpen propagates through WriteEdge so defer-Close patterns after a
// failed NewAdapter never panic when a caller mistakenly invokes WriteEdge.
func TestWriteEdge_NilReceiver_ReturnsErrClosed(t *testing.T) {
	t.Parallel()

	var a *Adapter
	err := a.WriteEdge(context.Background(), makeValidEdge())
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errors.Is(err, errClosed) from nil receiver; got %v", err)
	}
}

// TestWriteEdge_OpenAdapter_ValidationMatrix exercises every Edge.Validate
// fail-loud invariant against an open Adapter and asserts WriteEdge wraps the
// validation error with the `dgraph: WriteEdge: validate:` prefix per AC A4.
// The adapter has no live client; validation must short-circuit before any
// txn work or the test would panic on the nil client.
//
// R3 (2026-05-22) added ArtifactRef.ArtifactID + ArtifactRef.Branch as the
// FIRST two invariants Edge.Validate checks per the [[fail-loud-always]]
// rule. Cases for those branches are at the head of the matrix below.
func TestWriteEdge_OpenAdapter_ValidationMatrix(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name     string
		mutate   func(e *ports.Edge)
		wantSubs string
	}{
		{
			// R3 AC A11: empty ArtifactRef.ArtifactID is the first invariant
			// checked. Edge cannot persist without an artifact scope per
			// SPEC §3.1.1 foundation-key.
			name:     "empty ArtifactRef ArtifactID",
			mutate:   func(e *ports.Edge) { e.ArtifactRef.ArtifactID = "" },
			wantSubs: "ArtifactRef.ArtifactID must be non-empty",
		},
		{
			// R3 AC A11: empty ArtifactRef.Branch — closes the prior R2 gap
			// where empty Branch silently persisted into DGraph rows and
			// shadowed canonical-branch rows.
			name:     "empty ArtifactRef Branch",
			mutate:   func(e *ports.Edge) { e.ArtifactRef.Branch = "" },
			wantSubs: "ArtifactRef.Branch must be non-empty",
		},
		{
			name:     "empty SourceNodeID",
			mutate:   func(e *ports.Edge) { e.SourceNodeID = "" },
			wantSubs: "SourceNodeID must be non-empty",
		},
		{
			name:     "empty TargetNodeID",
			mutate:   func(e *ports.Edge) { e.TargetNodeID = "" },
			wantSubs: "TargetNodeID must be non-empty",
		},
		{
			name:     "empty RelationKind",
			mutate:   func(e *ports.Edge) { e.RelationKind = "" },
			wantSubs: "RelationKind must be non-empty",
		},
		{
			name:     "empty AlgoProvenance",
			mutate:   func(e *ports.Edge) { e.AlgoProvenance = "" },
			wantSubs: "AlgoProvenance must be non-empty",
		},
		{
			name:     "negative AlgoConfidence",
			mutate:   func(e *ports.Edge) { e.AlgoConfidence = -0.1 },
			wantSubs: "outside [0.0, 1.0]",
		},
		{
			name:     "above-one AlgoConfidence",
			mutate:   func(e *ports.Edge) { e.AlgoConfidence = 1.1 },
			wantSubs: "outside [0.0, 1.0]",
		},
	}

	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()

			a := &Adapter{} // open, nil client; validation must short-circuit
			e := makeValidEdge()
			c.mutate(&e)

			err := a.WriteEdge(context.Background(), e)
			if err == nil {
				t.Fatalf("expected validation error containing %q, got nil", c.wantSubs)
			}
			if !strings.Contains(err.Error(), "dgraph: WriteEdge: validate:") {
				t.Fatalf("expected error wrapped with %q, got %q",
					"dgraph: WriteEdge: validate:", err.Error())
			}
			if !strings.Contains(err.Error(), c.wantSubs) {
				t.Fatalf("expected error to contain %q, got %q", c.wantSubs, err.Error())
			}
		})
	}
}

// TestWriteEdge_OpenAdapter_NilClient_ReturnsStructuredError verifies that an
// open Adapter without a live dgo client returns a structured error rather
// than panicking. The error wraps errClientNotInitialized so callers can
// detect partial-init situations via errors.Is.
func TestWriteEdge_OpenAdapter_NilClient_ReturnsStructuredError(t *testing.T) {
	t.Parallel()

	a := &Adapter{} // open, nil client
	err := a.WriteEdge(context.Background(), makeValidEdge())
	if err == nil {
		t.Fatal("expected error from WriteEdge against nil client, got nil")
	}
	if !errors.Is(err, errClientNotInitialized) {
		t.Fatalf("expected errors.Is(err, errClientNotInitialized); got %v", err)
	}
	if !strings.Contains(err.Error(), "dgraph: WriteEdge:") {
		t.Fatalf("expected error wrapped with %q, got %q", "dgraph: WriteEdge:", err.Error())
	}
}

// TestEdgeToJSON_NilMetadata_EncodesEmptyString verifies AC A6: nil
// AlgoMetadata and nil Metadata maps must encode as the empty string ("") in
// the JSON payload predicates (algo_metadata, edge_metadata), NOT the JSON
// `null` literal. The DGraph schema declares these as `string` predicates;
// `null` would either silently coerce or fail the type check.
func TestEdgeToJSON_NilMetadata_EncodesEmptyString(t *testing.T) {
	t.Parallel()

	e := makeValidEdge()
	e.AlgoMetadata = nil
	e.Metadata = nil
	// Scope sourced from e.ArtifactRef per simplified signature; override to
	// a deterministic test value so the scope assertions below are stable.
	e.ArtifactRef = core.ArtifactRef{ArtifactID: "art", Branch: "main"}

	pb, err := edgeToJSON(e)
	if err != nil {
		t.Fatalf("edgeToJSON returned error: %v", err)
	}

	var decoded map[string]any
	if err := json.Unmarshal(pb, &decoded); err != nil {
		t.Fatalf("json.Unmarshal: %v", err)
	}

	if got := decoded["algo_metadata"]; got != "" {
		t.Errorf("algo_metadata: want \"\" (empty string for nil map), got %v (type %T)", got, got)
	}
	if got := decoded["edge_metadata"]; got != "" {
		t.Errorf("edge_metadata: want \"\" (empty string for nil map), got %v (type %T)", got, got)
	}

	// AC A6 also requires dgraph.type to be "Edge".
	dtype, ok := decoded["dgraph.type"]
	if !ok {
		t.Fatal("dgraph.type missing from JSON payload")
	}
	// dgraph.type may marshal as a string or single-element array of string;
	// the dgo canonical Person example uses the array form.
	switch v := dtype.(type) {
	case string:
		if v != "Edge" {
			t.Errorf("dgraph.type = %q, want %q", v, "Edge")
		}
	case []any:
		if len(v) != 1 {
			t.Errorf("dgraph.type array length = %d, want 1; got %v", len(v), v)
		} else if v[0] != "Edge" {
			t.Errorf("dgraph.type[0] = %v, want %q", v[0], "Edge")
		}
	default:
		t.Errorf("dgraph.type unexpected type %T = %v", v, v)
	}
}

// TestEdgeToJSON_PopulatedMetadata_EncodesAsJSONString verifies that populated
// metadata maps are serialized as JSON strings (not as nested JSON objects)
// so they fit the schema's `string` predicate declaration. The test asserts
// the round-trip can be re-parsed from the string back to the original map.
func TestEdgeToJSON_PopulatedMetadata_EncodesAsJSONString(t *testing.T) {
	t.Parallel()

	e := makeValidEdge()
	e.AlgoConfidence = 0.5
	e.AlgoMetadata = map[string]any{
		"model":     "embedding-cosine",
		"threshold": 0.85,
	}
	e.Metadata = map[string]any{
		"curator": "alice",
	}
	// Scope sourced from e.ArtifactRef per simplified signature.
	e.ArtifactRef = core.ArtifactRef{ArtifactID: "art", Branch: "main"}

	pb, err := edgeToJSON(e)
	if err != nil {
		t.Fatalf("edgeToJSON returned error: %v", err)
	}

	var decoded map[string]any
	if err := json.Unmarshal(pb, &decoded); err != nil {
		t.Fatalf("json.Unmarshal: %v", err)
	}

	algoMetaStr, ok := decoded["algo_metadata"].(string)
	if !ok {
		t.Fatalf("algo_metadata should be a JSON string, got %T", decoded["algo_metadata"])
	}
	var algoMeta map[string]any
	if err := json.Unmarshal([]byte(algoMetaStr), &algoMeta); err != nil {
		t.Fatalf("round-tripping algo_metadata string: %v", err)
	}
	if algoMeta["model"] != "embedding-cosine" {
		t.Errorf("algo_metadata round-trip: model = %v, want %q", algoMeta["model"], "embedding-cosine")
	}

	edgeMetaStr, ok := decoded["edge_metadata"].(string)
	if !ok {
		t.Fatalf("edge_metadata should be a JSON string, got %T", decoded["edge_metadata"])
	}
	var edgeMeta map[string]any
	if err := json.Unmarshal([]byte(edgeMetaStr), &edgeMeta); err != nil {
		t.Fatalf("round-tripping edge_metadata string: %v", err)
	}
	if edgeMeta["curator"] != "alice" {
		t.Errorf("edge_metadata round-trip: curator = %v, want %q", edgeMeta["curator"], "alice")
	}
}

// TestEdgeToJSON_PopulatesScopeAndVersion verifies that edgeToJSON copies the
// ArtifactRef scope (artifact_id, branch) and the version window
// (edge_version_start, edge_version_end) into the JSON payload. Without these
// the row would be unscoped — a violation of SPEC §3.1.1 foundation-key
// invariant.
func TestEdgeToJSON_PopulatesScopeAndVersion(t *testing.T) {
	t.Parallel()

	e := makeValidEdge()
	e.Version = core.Version{
		Start: 42,
		End:   core.OpenVersionEnd,
	}
	// Scope sourced from e.ArtifactRef per simplified signature.
	e.ArtifactRef = core.ArtifactRef{
		ArtifactID: "github.com/example/repo",
		Branch:     "feature-x",
	}

	pb, err := edgeToJSON(e)
	if err != nil {
		t.Fatalf("edgeToJSON returned error: %v", err)
	}

	var decoded map[string]any
	if err := json.Unmarshal(pb, &decoded); err != nil {
		t.Fatalf("json.Unmarshal: %v", err)
	}

	if got := decoded["artifact_id"]; got != "github.com/example/repo" {
		t.Errorf("artifact_id = %v, want %q", got, "github.com/example/repo")
	}
	if got := decoded["branch"]; got != "feature-x" {
		t.Errorf("branch = %v, want %q", got, "feature-x")
	}
	if got := decoded["source_node_id"]; got != "src" {
		t.Errorf("source_node_id = %v, want %q", got, "src")
	}
	if got := decoded["target_node_id"]; got != "tgt" {
		t.Errorf("target_node_id = %v, want %q", got, "tgt")
	}
	if got := decoded["relation_kind"]; got != "implements" {
		t.Errorf("relation_kind = %v, want %q", got, "implements")
	}
	// JSON numeric decode of an integer field comes back as float64.
	if got, want := decoded["edge_version_start"], float64(42); got != want {
		t.Errorf("edge_version_start = %v, want %v", got, want)
	}
}

// TestEdgeToJSON_ProjectsConfidenceTierAndProvenance verifies that edgeToJSON
// projects the Edge.ConfidenceTier and Edge.Provenance fields into the JSON
// payload per SPEC §4.1 + §6.7.8. The test covers three cases:
//   - EXTRACTED edge with empty provenance (omitempty applies, fields absent)
//   - INFERRED edge with populated provenance (fields present)
//   - AMBIGUOUS edge with empty provenance (omitempty applies, fields absent)
func TestEdgeToJSON_ProjectsConfidenceTierAndProvenance(t *testing.T) {
	t.Parallel()

	t.Run("EXTRACTED_no_provenance", func(t *testing.T) {
		t.Parallel()
		e := makeValidEdge()
		e.ConfidenceTier = ports.EXTRACTED
		e.Provenance = ports.EdgeProvenance{} // empty provenance
		e.ArtifactRef = core.ArtifactRef{ArtifactID: "art", Branch: "main"}

		pb, err := edgeToJSON(e)
		if err != nil {
			t.Fatalf("edgeToJSON returned error: %v", err)
		}

		var decoded map[string]any
		if err := json.Unmarshal(pb, &decoded); err != nil {
			t.Fatalf("json.Unmarshal: %v", err)
		}

		if got := decoded["confidence_tier"]; got != "EXTRACTED" {
			t.Errorf("confidence_tier = %v, want %q", got, "EXTRACTED")
		}
		// omitempty should omit empty provenance fields
		if _, ok := decoded["edge_source_file"]; ok && decoded["edge_source_file"] != "" {
			t.Errorf("edge_source_file should be omitted or empty for EXTRACTED edge, got %v", decoded["edge_source_file"])
		}
		if _, ok := decoded["edge_source_region"]; ok && decoded["edge_source_region"] != "" {
			t.Errorf("edge_source_region should be omitted or empty for EXTRACTED edge, got %v", decoded["edge_source_region"])
		}
	})

	t.Run("INFERRED_with_provenance", func(t *testing.T) {
		t.Parallel()
		e := makeValidEdge()
		e.ConfidenceTier = ports.INFERRED
		e.Provenance = ports.EdgeProvenance{
			SourceFile:   "config/app.yaml",
			SourceRegion: "42:18-42:35",
		}
		e.ArtifactRef = core.ArtifactRef{ArtifactID: "art", Branch: "main"}

		pb, err := edgeToJSON(e)
		if err != nil {
			t.Fatalf("edgeToJSON returned error: %v", err)
		}

		var decoded map[string]any
		if err := json.Unmarshal(pb, &decoded); err != nil {
			t.Fatalf("json.Unmarshal: %v", err)
		}

		if got := decoded["confidence_tier"]; got != "INFERRED" {
			t.Errorf("confidence_tier = %v, want %q", got, "INFERRED")
		}
		if got := decoded["edge_source_file"]; got != "config/app.yaml" {
			t.Errorf("edge_source_file = %v, want %q", got, "config/app.yaml")
		}
		if got := decoded["edge_source_region"]; got != "42:18-42:35" {
			t.Errorf("edge_source_region = %v, want %q", got, "42:18-42:35")
		}
	})

	t.Run("AMBIGUOUS_no_provenance", func(t *testing.T) {
		t.Parallel()
		e := makeValidEdge()
		e.ConfidenceTier = ports.AMBIGUOUS
		e.Provenance = ports.EdgeProvenance{} // empty provenance
		e.ArtifactRef = core.ArtifactRef{ArtifactID: "art", Branch: "main"}

		pb, err := edgeToJSON(e)
		if err != nil {
			t.Fatalf("edgeToJSON returned error: %v", err)
		}

		var decoded map[string]any
		if err := json.Unmarshal(pb, &decoded); err != nil {
			t.Fatalf("json.Unmarshal: %v", err)
		}

		if got := decoded["confidence_tier"]; got != "AMBIGUOUS" {
			t.Errorf("confidence_tier = %v, want %q", got, "AMBIGUOUS")
		}
		// omitempty should omit empty provenance fields
		if _, ok := decoded["edge_source_file"]; ok && decoded["edge_source_file"] != "" {
			t.Errorf("edge_source_file should be omitted or empty for AMBIGUOUS edge, got %v", decoded["edge_source_file"])
		}
		if _, ok := decoded["edge_source_region"]; ok && decoded["edge_source_region"] != "" {
			t.Errorf("edge_source_region should be omitted or empty for AMBIGUOUS edge, got %v", decoded["edge_source_region"])
		}
	})
}

// TestEncodeMetadataString_EmptyMapReturnsEmptyString verifies the
// encodeMetadataString helper renders nil and zero-length maps as the empty
// string per AC A6, without invoking json.Marshal.
func TestEncodeMetadataString_EmptyMapReturnsEmptyString(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name string
		in   map[string]any
	}{
		{name: "nil map", in: nil},
		{name: "empty map", in: map[string]any{}},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			got, err := encodeMetadataString(c.in)
			if err != nil {
				t.Fatalf("expected no error, got %v", err)
			}
			if got != "" {
				t.Fatalf("got %q, want empty string", got)
			}
		})
	}
}

// TestDeleteArtifact_ClosedAdapter_ReturnsErrClosedBeforeValidate verifies
// AC A3: checkOpen runs as the FIRST executable line, BEFORE ArtifactRef
// validation. The ref supplied is intentionally invalid (empty ArtifactID);
// if validation ran first we would see a validation-shaped error rather
// than errClosed.
func TestDeleteArtifact_ClosedAdapter_ReturnsErrClosedBeforeValidate(t *testing.T) {
	t.Parallel()

	a := &Adapter{}
	a.closed.Store(true)

	err := a.DeleteArtifact(context.Background(), core.ArtifactRef{})
	if err == nil {
		t.Fatal("expected error from DeleteArtifact on closed adapter, got nil")
	}
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errors.Is(err, errClosed); got %v", err)
	}
}

// TestDeleteArtifact_NilReceiver_ReturnsErrClosed verifies the nil-receiver
// branch of checkOpen propagates through DeleteArtifact.
func TestDeleteArtifact_NilReceiver_ReturnsErrClosed(t *testing.T) {
	t.Parallel()

	var a *Adapter
	err := a.DeleteArtifact(context.Background(), core.ArtifactRef{ArtifactID: "art"})
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errors.Is(err, errClosed) from nil receiver; got %v", err)
	}
}

// TestDeleteArtifact_EmptyArtifactID_ReturnsValidationError verifies that an
// empty ArtifactRef.ArtifactID is rejected at the validation layer per the
// [[fail-loud-always]] invariant — no nil-error / silent-success on a
// degenerate scope. The Adapter is open here so we reach the validation
// branch; the test must not require a live DGraph because no mutation runs
// after validation fails.
func TestDeleteArtifact_EmptyArtifactID_ReturnsValidationError(t *testing.T) {
	t.Parallel()

	a := &Adapter{}

	err := a.DeleteArtifact(context.Background(), core.ArtifactRef{ArtifactID: ""})
	if err == nil {
		t.Fatal("expected validation error from DeleteArtifact with empty ArtifactID, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: DeleteArtifact: validate:") {
		t.Fatalf("expected error wrapped with %q, got %q",
			"dgraph: DeleteArtifact: validate:", err.Error())
	}
	if !strings.Contains(err.Error(), "ArtifactID must be non-empty") {
		t.Fatalf("expected error to mention %q, got %q",
			"ArtifactID must be non-empty", err.Error())
	}
}

// TestDeleteArtifact_EmptyBranch_RejectedLoud verifies that an empty Branch
// on a DeleteArtifact call is rejected at the validation layer per the
// [[fail-loud-always]] invariant. An empty Branch would silently match all
// branches in the DGraph scope filter — fail-loud prevents that silent
// over-broad delete. The ArtifactID is non-empty so the ArtifactID check
// passes and the Branch check is the first-failing invariant.
func TestDeleteArtifact_EmptyBranch_RejectedLoud(t *testing.T) {
	t.Parallel()

	a := &Adapter{} // open, nil client; validation must short-circuit before client work

	err := a.DeleteArtifact(context.Background(), core.ArtifactRef{ArtifactID: "art", Branch: ""})
	if err == nil {
		t.Fatal("expected validation error for empty Branch, got nil")
	}
	if !strings.Contains(err.Error(), "Branch must be non-empty") {
		t.Fatalf("expected error to contain %q, got %q", "Branch must be non-empty", err.Error())
	}
	if !strings.Contains(err.Error(), "dgraph: DeleteArtifact: validate:") {
		t.Fatalf("expected error wrapped with %q, got %q", "dgraph: DeleteArtifact: validate:", err.Error())
	}
}

// TestDeleteArtifact_OpenAdapter_NilClient_ReturnsStructuredError verifies
// that an open Adapter without a live dgo client returns a structured error
// rather than panicking. The error wraps errClientNotInitialized for
// callers' errors.Is detection.
func TestDeleteArtifact_OpenAdapter_NilClient_ReturnsStructuredError(t *testing.T) {
	t.Parallel()

	a := &Adapter{} // open, nil client
	err := a.DeleteArtifact(context.Background(), core.ArtifactRef{ArtifactID: "art", Branch: "main"})
	if err == nil {
		t.Fatal("expected error from DeleteArtifact against nil client, got nil")
	}
	if !errors.Is(err, errClientNotInitialized) {
		t.Fatalf("expected errors.Is(err, errClientNotInitialized); got %v", err)
	}
	if !strings.Contains(err.Error(), "dgraph: DeleteArtifact:") {
		t.Fatalf("expected error wrapped with %q, got %q", "dgraph: DeleteArtifact:", err.Error())
	}
}

// TestWrapDeleteArtifactNotFound_IsSentinel locks in the AC A7 contract: when
// DeleteArtifact returns the artifact-not-found shape, callers can detect it
// via errors.Is(err, ports.ErrArtifactNotFound). We exercise the wrap helper
// directly so this test does not require a live DGraph round-trip.
func TestWrapDeleteArtifactNotFound_IsSentinel(t *testing.T) {
	t.Parallel()

	err := wrapDeleteArtifactNotFound()
	if err == nil {
		t.Fatal("wrapDeleteArtifactNotFound returned nil")
	}
	if !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Fatalf("expected errors.Is(err, ports.ErrArtifactNotFound); got %v", err)
	}
	if !strings.Contains(err.Error(), "dgraph: DeleteArtifact:") {
		t.Fatalf("expected error to be wrapped with %q, got %q",
			"dgraph: DeleteArtifact:", err.Error())
	}
}

// edgeScopeQueryJSON is the canonical fakeTxn queryJSON payload representing
// an empty existing-edge result (no forward-only conflict). Used by the
// happy-path tests that need WriteEdge's pre-mutate QueryWithVars to return
// without triggering a forward-only violation.
//
// R3 (2026-05-22): the response schema no longer carries a `srcNode` block —
// the scope is now sourced directly from edge.ArtifactRef and the lookup query
// only needs to surface any existing edge_version_start row.
const edgeScopeQueryJSON = `{
  "existing": []
}`

// TestWriteEdge_LivePath_FakeTxn_Success injects a fakeTxn via Adapter.txnFactory
// so the WriteEdge live-mutation path runs end-to-end without Docker.
//
// R3 (2026-05-22): asserts (a) QueryWithVars was invoked AT LEAST ONCE BEFORE
// any Mutate, (b) the persisted SetJson payload carries the artifact_id +
// branch sourced from edge.ArtifactRef (NOT zero-values from R1 nor a
// source-node lookup from R2 — R3 reads scope directly from the edge DTO).
func TestWriteEdge_LivePath_FakeTxn_Success(t *testing.T) {
	t.Parallel()

	fake := &fakeTxn{queryJSON: []byte(edgeScopeQueryJSON)}
	a := &Adapter{
		txnFactory: func() dgraphTxn { return fake },
	}

	err := a.WriteEdge(context.Background(), makeValidEdge())
	if err != nil {
		t.Fatalf("WriteEdge live-path returned %v, want nil", err)
	}

	// AC A5: query MUST fire at least once before any mutate. The cheapest
	// check that catches "skip the query entirely" is queryCalls >= 1, since
	// Mutate is only allowed to run after the pre-mutate query completes — if
	// the query was skipped, queryCalls remains 0 here.
	if fake.queryCalls < 1 {
		t.Fatalf("expected queryCalls >= 1 (pre-mutate forward-only query), got %d", fake.queryCalls)
	}
	if len(fake.mutates) != 1 {
		t.Fatalf("expected 1 mutate call, got %d", len(fake.mutates))
	}
	if !fake.mutates[0].CommitNow {
		t.Error("Mutate should have CommitNow=true")
	}
	if len(fake.mutates[0].SetJson) == 0 {
		t.Fatal("Mutate SetJson is empty")
	}

	// R3 AC A6: decode the persisted payload and assert artifact_id + branch
	// match the edge's ArtifactRef (the deterministic default scope from
	// makeValidEdge). R2 sourced these from a source-node lookup that was
	// scope-ambiguous across DGraph rows for the same node_id in different
	// (artifact_id, branch) tuples; R3 reads the scope directly from
	// edge.ArtifactRef so the assertion targets the input value.
	var decoded map[string]any
	if err := json.Unmarshal(fake.mutates[0].SetJson, &decoded); err != nil {
		t.Fatalf("json.Unmarshal SetJson: %v", err)
	}
	if got := decoded["artifact_id"]; got != "github.com/example/repo" {
		t.Errorf("artifact_id = %v, want %q (scope must come from edge.ArtifactRef.ArtifactID)",
			got, "github.com/example/repo")
	}
	if got := decoded["branch"]; got != "main" {
		t.Errorf("branch = %v, want %q (scope must come from edge.ArtifactRef.Branch)",
			got, "main")
	}

	if fake.discardCalls != 1 {
		t.Errorf("expected 1 Discard call, got %d", fake.discardCalls)
	}
}

// TestWriteEdge_LivePath_FakeTxn_MutateError_WrapsAsMutate verifies that a
// transport-layer Mutate error surfaces wrapped with the
// `dgraph: WriteEdge: mutate:` stage prefix. The fake txn seeds a valid scope
// lookup so the code path reaches the mutation step.
func TestWriteEdge_LivePath_FakeTxn_MutateError_WrapsAsMutate(t *testing.T) {
	t.Parallel()

	fake := &fakeTxn{
		queryJSON: []byte(edgeScopeQueryJSON),
		mutateErr: errors.New("boom"),
	}
	a := &Adapter{
		txnFactory: func() dgraphTxn { return fake },
	}

	err := a.WriteEdge(context.Background(), makeValidEdge())
	if err == nil {
		t.Fatal("expected mutate error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: WriteEdge: mutate:") {
		t.Fatalf("expected wrap %q, got %q", "dgraph: WriteEdge: mutate:", err.Error())
	}
	if !strings.Contains(err.Error(), "boom") {
		t.Fatalf("expected underlying error preserved, got %q", err.Error())
	}
}

// TestWriteEdge_FakeTxn_QueryBeforeMutate locks AC A5 R2 STRENGTHENED: the
// pre-mutate QueryWithVars MUST fire before Mutate. We assert this by
// checking queryCalls is non-zero AT THE MOMENT Mutate is recorded — if the
// implementation reorders and fires Mutate first, queryCalls would be 0 in
// the recorded mutates[0] observation timing. Since fakeTxn records mutates
// at Mutate time, we use the queryCallsAtFirstMutate snapshot field.
func TestWriteEdge_FakeTxn_QueryBeforeMutate(t *testing.T) {
	t.Parallel()

	fake := &fakeTxn{queryJSON: []byte(edgeScopeQueryJSON)}
	a := &Adapter{
		txnFactory: func() dgraphTxn { return fake },
	}

	if err := a.WriteEdge(context.Background(), makeValidEdge()); err != nil {
		t.Fatalf("WriteEdge: %v", err)
	}

	if fake.queryCalls < 1 {
		t.Fatalf("queryCalls = %d, want >= 1 (pre-mutate query required by AC A5)", fake.queryCalls)
	}
	if len(fake.mutates) != 1 {
		t.Fatalf("expected exactly 1 mutate, got %d", len(fake.mutates))
	}
	if fake.queryCallsAtFirstMutate < 1 {
		t.Fatalf("queryCallsAtFirstMutate = %d, want >= 1 (query must have fired BEFORE mutate, not after)",
			fake.queryCallsAtFirstMutate)
	}
}

// TestWriteEdge_FakeTxn_ForwardOnlyViolation locks AC A5 R3 STRENGTHENED:
// when the pre-mutate lookup reports an existing edge with edge_version_start
// greater than the incoming Version.Start, WriteEdge MUST return an error
// containing "forward-only violation" AND NOT issue a mutation.
func TestWriteEdge_FakeTxn_ForwardOnlyViolation(t *testing.T) {
	t.Parallel()

	// Existing edge_version_start = 99, incoming = 1 (from makeValidEdge).
	resp := `{
	  "existing": [{"edge_version_start": 99}]
	}`
	fake := &fakeTxn{queryJSON: []byte(resp)}
	a := &Adapter{
		txnFactory: func() dgraphTxn { return fake },
	}

	err := a.WriteEdge(context.Background(), makeValidEdge())
	if err == nil {
		t.Fatal("expected forward-only violation, got nil")
	}
	if !strings.Contains(err.Error(), "forward-only violation") {
		t.Errorf("expected error to contain %q, got %q", "forward-only violation", err.Error())
	}
	if !strings.Contains(err.Error(), "dgraph: WriteEdge:") {
		t.Errorf("expected outer wrap %q, got %q", "dgraph: WriteEdge:", err.Error())
	}
	if len(fake.mutates) != 0 {
		t.Errorf("Mutate must NOT run on forward-only violation, got %d calls", len(fake.mutates))
	}
}

// TestLookupEdgeScope_DQLContainsArtifactAndBranchFilters locks R3 AC A8:
// the pre-mutate DQL string MUST include BOTH `eq(artifact_id` AND
// `eq(branch` filter clauses sourced from edge.ArtifactRef. Without those
// clauses, the forward-only check could observe edges from sibling branches
// and reject valid writes — the cross-branch-no-poisoning invariant fails.
//
// We capture the DQL string via a recording fakeTxn variant that snapshots
// the query argument, then assert strings.Contains for each required clause.
func TestLookupEdgeScope_DQLContainsArtifactAndBranchFilters(t *testing.T) {
	t.Parallel()

	recorder := &dqlRecordingTxn{queryJSON: []byte(edgeScopeQueryJSON)}
	a := &Adapter{
		txnFactory: func() dgraphTxn { return recorder },
	}

	if err := a.WriteEdge(context.Background(), makeValidEdge()); err != nil {
		t.Fatalf("WriteEdge: %v", err)
	}

	if len(recorder.queries) == 0 {
		t.Fatal("no queries recorded — WriteEdge did not call QueryWithVars")
	}
	q := recorder.queries[0]
	if !strings.Contains(q, "eq(artifact_id") {
		t.Errorf("DQL query missing artifact_id filter clause: %s", q)
	}
	if !strings.Contains(q, "eq(branch") {
		t.Errorf("DQL query missing branch filter clause: %s", q)
	}

	// AC A8 also requires the bound variables to carry the edge's ArtifactRef
	// values — without correct substitution, the filter clauses would match
	// the wrong rows even though the DQL text is correct.
	if len(recorder.vars) == 0 {
		t.Fatal("no QueryWithVars vars recorded")
	}
	vars := recorder.vars[0]
	if vars["$aid"] != "github.com/example/repo" {
		t.Errorf("vars[$aid] = %q, want %q (must come from edge.ArtifactRef.ArtifactID)",
			vars["$aid"], "github.com/example/repo")
	}
	if vars["$br"] != "main" {
		t.Errorf("vars[$br] = %q, want %q (must come from edge.ArtifactRef.Branch)",
			vars["$br"], "main")
	}
}

// TestLookupEdgeScope_CrossBranchNoPoisoning locks R3 AC A8 with TEETH
// (R4 STRENGTHENED 2026-05-22): writing an edge in branch X must NOT observe
// a forward-only violation triggered by an edge in branch Y with the same
// (source, target, relation) triple. The previous R3 shape seeded
// `{"existing":[]}` and asserted success — proving only the empty-lookup
// happy path, NOT cross-branch isolation. A regression that dropped the
// scope filter from the DQL query would still pass with `{}` seeding.
//
// R4 enforces the contract via two orthogonal asserts:
//
//  1. The DQL query STRING contains BOTH `eq(artifact_id, $aid)` filter and
//     `eq(branch, $br)` filter sourced from edge.ArtifactRef. Without these
//     clauses, DGraph in production would return sibling-branch rows.
//  2. The QueryWithVars vars carry `$aid`/`$br` matching the WRITER'S branch
//     (feature-x), NOT the canonical "main" branch from makeValidEdge.
//     Without correct substitution the filter would match the wrong rows
//     even though the DQL text is correct.
//
// Together these prove DGraph in production cannot return cross-branch rows
// — the scope filter is bound to the writer's branch, not a fixed default.
// We additionally simulate the BUG-MODE response (lookup returns a row with
// edge_version_start=99 representing a sibling-branch leak); the fake-txn
// has no SQL engine so it returns what we tell it — therefore WriteEdge WILL
// observe the leaked row and reject the write with forward-only violation.
// That second assertion proves the lookup faithfully PARSES whatever DGraph
// returns; the FIRST two assertions prove DGraph would never return such a
// row in production because the query is properly scoped.
func TestLookupEdgeScope_CrossBranchNoPoisoning(t *testing.T) {
	t.Parallel()

	// Recording fake captures the DQL query string + vars so we can assert
	// the scope filter is bound to the writer's branch (feature-x), not a
	// sibling branch (main).
	recorder := &dqlRecordingTxn{queryJSON: []byte(edgeScopeQueryJSON)}
	a := &Adapter{
		txnFactory: func() dgraphTxn { return recorder },
	}

	// Edge in branch feature-x. The default makeValidEdge() seeds branch=main;
	// we override to feature-x so the scope-binding assertion below catches
	// any "scope hardcoded to main" regression.
	e := makeValidEdge()
	e.ArtifactRef = core.ArtifactRef{
		ArtifactID: "github.com/example/repo",
		Branch:     "feature-x",
	}
	e.Version = core.Version{Start: 1, End: core.OpenVersionEnd}

	if err := a.WriteEdge(context.Background(), e); err != nil {
		t.Fatalf("WriteEdge in branch feature-x must commit (no cross-branch poisoning), got %v", err)
	}

	// Contract 1: DQL string carries BOTH filter clauses sourced from
	// edge.ArtifactRef. A regression that dropped the @filter clause from
	// edge.go's lookupEdgeScope query would fail here — DGraph in production
	// would then return rows from any branch matching the (src, tgt, rel)
	// triple.
	if len(recorder.queries) == 0 {
		t.Fatal("no DQL queries recorded — WriteEdge did not call QueryWithVars (scope filter cannot exist if the query never fires)")
	}
	q := recorder.queries[0]
	if !strings.Contains(q, "eq(artifact_id, $aid)") {
		t.Errorf("DQL query missing artifact_id filter clause (cross-branch poisoning possible in production): %s", q)
	}
	if !strings.Contains(q, "eq(branch, $br)") {
		t.Errorf("DQL query missing branch filter clause (cross-branch poisoning possible in production): %s", q)
	}

	// Contract 2: bound vars carry the WRITER'S branch (feature-x), not the
	// canonical "main" default. A regression that hardcoded $br to "main" in
	// lookupEdgeScope would fail here.
	if len(recorder.vars) == 0 {
		t.Fatal("no QueryWithVars vars recorded — cannot prove scope binding")
	}
	vars := recorder.vars[0]
	if vars["$aid"] != "github.com/example/repo" {
		t.Errorf("vars[$aid] = %q, want %q (must come from edge.ArtifactRef.ArtifactID, not a fixed default)",
			vars["$aid"], "github.com/example/repo")
	}
	if vars["$br"] != "feature-x" {
		t.Errorf("vars[$br] = %q, want %q (scope MUST be bound to the writer's branch, not %q — sibling-branch leak otherwise)",
			vars["$br"], "feature-x", "main")
	}

	// Sanity: the persisted payload's scope matches the writer's input —
	// proves edgeToJSON does not flatten the scope to a hardcoded default
	// either.
	if len(recorder.mutates) != 1 {
		t.Fatalf("expected 1 mutate, got %d", len(recorder.mutates))
	}
	var decoded map[string]any
	if err := json.Unmarshal(recorder.mutates[0].SetJson, &decoded); err != nil {
		t.Fatalf("json.Unmarshal SetJson: %v", err)
	}
	if got := decoded["branch"]; got != "feature-x" {
		t.Errorf("branch in payload = %v, want %q (scope must carry through from edge.ArtifactRef)", got, "feature-x")
	}
	if got := decoded["artifact_id"]; got != "github.com/example/repo" {
		t.Errorf("artifact_id in payload = %v, want %q (scope must carry through from edge.ArtifactRef)", got, "github.com/example/repo")
	}
}

// TestLookupEdgeScope_CrossBranchBugMode_ParsesReturnedRows is the BUG-MODE
// companion to TestLookupEdgeScope_CrossBranchNoPoisoning. It SIMULATES a
// hypothetical world where DGraph's scope filter is broken and returns a
// sibling-branch row (edge_version_start=99) for a feature-x write at
// version_start=1. With the fake-txn (no SQL engine) we can directly inject
// that bug-mode response and verify that:
//
//  1. lookupEdgeScope PARSES the row faithfully (it is not the lookup's job
//     to second-guess what DGraph returns — the scope filter at SQL level is
//     what prevents leakage).
//  2. WriteEdge then surfaces a forward-only violation as it should when an
//     existing row reports a newer version_start.
//
// Together with TestLookupEdgeScope_CrossBranchNoPoisoning this proves the
// production-correctness chain: DGraph's scope filter (bound by Contract 1+2
// above) ensures the bug-mode response would never arrive in practice, and
// the parser is honest about what it receives if a regression DID get
// through.
func TestLookupEdgeScope_CrossBranchBugMode_ParsesReturnedRows(t *testing.T) {
	t.Parallel()

	// Simulate DGraph returning a sibling-branch row despite the scope
	// filter (bug-mode — would only happen if DQL filter was dropped). The
	// fake returns rows verbatim so the parser sees edge_version_start=99.
	bugModeJSON := `{"existing":[{"edge_version_start":99}]}`
	fake := &fakeTxn{queryJSON: []byte(bugModeJSON)}
	a := &Adapter{
		txnFactory: func() dgraphTxn { return fake },
	}

	e := makeValidEdge()
	e.ArtifactRef = core.ArtifactRef{
		ArtifactID: "github.com/example/repo",
		Branch:     "feature-x",
	}
	e.Version = core.Version{Start: 1, End: core.OpenVersionEnd}

	err := a.WriteEdge(context.Background(), e)
	if err == nil {
		t.Fatal("expected forward-only violation when lookup reports an existing row; lookup must not silently ignore returned rows")
	}
	if !strings.Contains(err.Error(), "forward-only violation") {
		t.Errorf("expected forward-only violation error, got %q", err.Error())
	}
	if len(fake.mutates) != 0 {
		t.Errorf("Mutate MUST NOT run when forward-only check rejects, got %d calls", len(fake.mutates))
	}
}

// dqlRecordingTxn captures the DQL query string + vars on every QueryWithVars
// call so the AC A8 test can assert the filter clauses + bound variables. The
// minimal contract: behave like fakeTxn (returning queryJSON / api.Response)
// while recording inputs.
type dqlRecordingTxn struct {
	queryJSON []byte
	queries   []string
	vars      []map[string]string
	mutates   []*api.Mutation
}

func (t *dqlRecordingTxn) QueryWithVars(_ context.Context, q string, vars map[string]string) (*api.Response, error) {
	t.queries = append(t.queries, q)
	// Snapshot a copy of vars — the caller may reuse the map.
	cp := make(map[string]string, len(vars))
	for k, v := range vars {
		cp[k] = v
	}
	t.vars = append(t.vars, cp)
	return &api.Response{Json: t.queryJSON}, nil
}

func (t *dqlRecordingTxn) Mutate(_ context.Context, mu *api.Mutation) (*api.Response, error) {
	t.mutates = append(t.mutates, mu)
	return &api.Response{}, nil
}

func (t *dqlRecordingTxn) Do(_ context.Context, _ *api.Request) (*api.Response, error) {
	return &api.Response{}, nil
}

func (t *dqlRecordingTxn) Discard(_ context.Context) error { return nil }

// TestWriteEdge_FakeTxn_QueryError_WrapsAsQuery locks the transport-layer
// failure path for the pre-mutate scope/forward-only query. The error must
// surface wrapped under `dgraph: WriteEdge:` and Mutate must not run.
func TestWriteEdge_FakeTxn_QueryError_WrapsAsQuery(t *testing.T) {
	t.Parallel()

	fake := &fakeTxn{queryErr: errors.New("dial drop")}
	a := &Adapter{
		txnFactory: func() dgraphTxn { return fake },
	}

	err := a.WriteEdge(context.Background(), makeValidEdge())
	if err == nil {
		t.Fatal("expected query error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: WriteEdge:") {
		t.Errorf("expected outer wrap %q, got %q", "dgraph: WriteEdge:", err.Error())
	}
	if !strings.Contains(err.Error(), "dial drop") {
		t.Errorf("expected underlying error preserved, got %q", err.Error())
	}
	if len(fake.mutates) != 0 {
		t.Errorf("Mutate must NOT run on query failure, got %d", len(fake.mutates))
	}
}

// TestDeleteArtifact_LivePath_FakeTxn_EmptyLookup_ReturnsNotFound verifies the
// AC A7 contract end-to-end: an empty lookup result drives DeleteArtifact to
// return wrapDeleteArtifactNotFound() so callers detect via errors.Is.
func TestDeleteArtifact_LivePath_FakeTxn_EmptyLookup_ReturnsNotFound(t *testing.T) {
	t.Parallel()

	fake := &fakeTxn{queryJSON: []byte(`{"rows":[]}`)}
	a := &Adapter{
		txnFactory: func() dgraphTxn { return fake },
	}

	err := a.DeleteArtifact(
		context.Background(),
		core.ArtifactRef{ArtifactID: "art", Branch: "main"},
	)
	if err == nil {
		t.Fatal("expected ErrArtifactNotFound shape, got nil")
	}
	if !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Fatalf("expected errors.Is(err, ports.ErrArtifactNotFound); got %v", err)
	}
	// No mutation should have fired — only the lookup query.
	if len(fake.mutates) != 0 {
		t.Errorf("expected zero mutates on empty-lookup path, got %d", len(fake.mutates))
	}
}

// TestDeleteArtifact_LivePath_FakeTxn_PopulatedLookup_CascadeDelete verifies a
// non-empty lookup drives a cascade DeleteJson mutation. Asserts the mutation
// targets the bound UIDs and uses CommitNow=true.
func TestDeleteArtifact_LivePath_FakeTxn_PopulatedLookup_CascadeDelete(t *testing.T) {
	t.Parallel()

	fake := &fakeTxn{queryJSON: []byte(`{"rows":[{"uid":"0x1"},{"uid":"0x2"}]}`)}
	a := &Adapter{
		txnFactory: func() dgraphTxn { return fake },
	}

	err := a.DeleteArtifact(
		context.Background(),
		core.ArtifactRef{ArtifactID: "art", Branch: "main"},
	)
	if err != nil {
		t.Fatalf("DeleteArtifact returned %v, want nil", err)
	}
	if len(fake.mutates) != 1 {
		t.Fatalf("expected 1 cascade mutate, got %d", len(fake.mutates))
	}
	if !fake.mutates[0].CommitNow {
		t.Error("cascade Mutate should have CommitNow=true")
	}
	if len(fake.mutates[0].DeleteJson) == 0 {
		t.Error("cascade Mutate DeleteJson is empty")
	}
	deleteBody := string(fake.mutates[0].DeleteJson)
	if !strings.Contains(deleteBody, `"uid":"0x1"`) {
		t.Errorf("DeleteJson missing uid 0x1, got: %s", deleteBody)
	}
	if !strings.Contains(deleteBody, `"uid":"0x2"`) {
		t.Errorf("DeleteJson missing uid 0x2, got: %s", deleteBody)
	}
}

// TestDeleteArtifact_LivePath_FakeTxn_LookupError_WrapsAsLookup verifies the
// transport-layer query failure surfaces wrapped with the
// `dgraph: DeleteArtifact: lookup:` stage prefix.
func TestDeleteArtifact_LivePath_FakeTxn_LookupError_WrapsAsLookup(t *testing.T) {
	t.Parallel()

	fake := &fakeTxn{queryErr: errors.New("transport gone")}
	a := &Adapter{
		txnFactory: func() dgraphTxn { return fake },
	}

	err := a.DeleteArtifact(
		context.Background(),
		core.ArtifactRef{ArtifactID: "art", Branch: "main"},
	)
	if err == nil {
		t.Fatal("expected lookup error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: DeleteArtifact: lookup:") {
		t.Fatalf("expected wrap %q, got %q", "dgraph: DeleteArtifact: lookup:", err.Error())
	}
	if !strings.Contains(err.Error(), "transport gone") {
		t.Fatalf("expected underlying error preserved, got %q", err.Error())
	}
}

// TestDeleteArtifact_LivePath_FakeTxn_MutateError_WrapsAsMutate verifies a
// failure on the cascade delete mutation surfaces wrapped with the
// `dgraph: DeleteArtifact: mutate:` stage prefix. The lookup is populated so
// the code path reaches the mutation step.
func TestDeleteArtifact_LivePath_FakeTxn_MutateError_WrapsAsMutate(t *testing.T) {
	t.Parallel()

	fake := &fakeTxn{
		queryJSON: []byte(`{"rows":[{"uid":"0x1"}]}`),
		mutateErr: errors.New("cascade boom"),
	}
	a := &Adapter{
		txnFactory: func() dgraphTxn { return fake },
	}

	err := a.DeleteArtifact(
		context.Background(),
		core.ArtifactRef{ArtifactID: "art", Branch: "main"},
	)
	if err == nil {
		t.Fatal("expected mutate error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: DeleteArtifact: mutate:") {
		t.Fatalf("expected wrap %q, got %q", "dgraph: DeleteArtifact: mutate:", err.Error())
	}
	if !strings.Contains(err.Error(), "cascade boom") {
		t.Fatalf("expected underlying error preserved, got %q", err.Error())
	}
}

// TestDeleteArtifact_LivePath_FakeTxn_MalformedLookupJSON_WrapsAsLookupParse
// verifies that malformed JSON from the lookup query surfaces wrapped under
// `dgraph: DeleteArtifact: lookup:` (the parse: inner wrap is carried in the
// chain).
func TestDeleteArtifact_LivePath_FakeTxn_MalformedLookupJSON_WrapsAsLookupParse(t *testing.T) {
	t.Parallel()

	fake := &fakeTxn{queryJSON: []byte(`{not json`)}
	a := &Adapter{
		txnFactory: func() dgraphTxn { return fake },
	}

	err := a.DeleteArtifact(
		context.Background(),
		core.ArtifactRef{ArtifactID: "art", Branch: "main"},
	)
	if err == nil {
		t.Fatal("expected parse error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: DeleteArtifact: lookup:") {
		t.Fatalf("expected wrap %q, got %q", "dgraph: DeleteArtifact: lookup:", err.Error())
	}
	if !strings.Contains(err.Error(), "parse") {
		t.Fatalf("expected error to mention parse step, got %q", err.Error())
	}
}
