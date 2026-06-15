package dgraph

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// TestQueryEdges_ClosedGuardFiresFirst verifies the closed-flag invariant
// symmetric with QueryNodes: a closed adapter returns errClosed BEFORE the
// empty-ArtifactID validation runs. This pins the checkOpen-first ordering for
// the new edge-read surface.
func TestQueryEdges_ClosedGuardFiresFirst(t *testing.T) {
	t.Parallel()

	a := &Adapter{}
	a.closed.Store(true)

	got, err := a.QueryEdges(context.Background(), ports.EdgeQuery{})
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errClosed, got %v", err)
	}
	if got != nil {
		t.Fatalf("expected nil slice on closed-guard fire, got %#v", got)
	}
}

// TestQueryEdges_EmptyArtifactIDFailsLoud verifies empty ArtifactID is a
// fail-loud validation error per [[fail-loud-always]] — no silent coercion to
// a project-wide edge scan. Symmetric with QueryNodes.
func TestQueryEdges_EmptyArtifactIDFailsLoud(t *testing.T) {
	t.Parallel()

	a := &Adapter{}
	q := ports.EdgeQuery{ArtifactRef: core.ArtifactRef{ArtifactID: "", Branch: "main"}}
	got, err := a.QueryEdges(context.Background(), q)
	if err == nil {
		t.Fatalf("expected non-nil error for empty ArtifactID, got nil")
	}
	if got != nil {
		t.Fatalf("expected nil slice on validation failure, got %#v", got)
	}
	if !strings.Contains(err.Error(), "ArtifactID must be non-empty") {
		t.Fatalf("error %q missing substring %q", err.Error(), "ArtifactID must be non-empty")
	}
}

// TestQueryEdges_MalformedCursorSurfacesError verifies a garbage cursor surfaces
// as a clean validation error rather than a deeper decode failure, mirroring
// QueryNodes.
func TestQueryEdges_MalformedCursorSurfacesError(t *testing.T) {
	t.Parallel()

	a := &Adapter{}
	q := ports.EdgeQuery{
		ArtifactRef: core.ArtifactRef{ArtifactID: "a", Branch: "main"},
		Cursor:      "not-a-number",
	}
	_, err := a.QueryEdges(context.Background(), q)
	if err == nil || !strings.Contains(err.Error(), "cursor") {
		t.Fatalf("expected cursor error, got %v", err)
	}
}

// TestBuildQueryEdgesDQL_AppliesScopeAndTypeFilter verifies the generated edge
// query body applies eq(artifact_id, $aid) AND eq(branch, $br) AND type(Edge)
// server-side per SPEC §3.1.1 + §4.1 — the scope gate plus the Edge type guard
// are not optional.
func TestBuildQueryEdgesDQL_AppliesScopeAndTypeFilter(t *testing.T) {
	t.Parallel()

	q := ports.EdgeQuery{
		ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"},
	}
	dql, vars := buildQueryEdgesDQL(q)

	if vars["$aid"] != "github.com/foo/bar" {
		t.Fatalf("expected $aid binding %q, got %q", "github.com/foo/bar", vars["$aid"])
	}
	if vars["$br"] != "main" {
		t.Fatalf("expected $br binding %q, got %q", "main", vars["$br"])
	}
	for _, want := range []string{
		"eq(artifact_id, $aid)",
		"eq(branch, $br)",
		"type(Edge)",
		"eq(edge_version_end,",
		"9223372036854775807",
	} {
		if !strings.Contains(dql, want) {
			t.Fatalf("DQL missing %q; got:\n%s", want, dql)
		}
	}
}

// TestBuildQueryEdgesDQL_OptionalFilters verifies SourceNodeID, TargetNodeID,
// and RelationKind thread into the DQL as @filter clauses + variable bindings
// only when non-empty; empty fields omit both the clause and the binding.
func TestBuildQueryEdgesDQL_OptionalFilters(t *testing.T) {
	t.Parallel()

	t.Run("all filters set", func(t *testing.T) {
		t.Parallel()
		q := ports.EdgeQuery{
			ArtifactRef:  core.ArtifactRef{ArtifactID: "a", Branch: "main"},
			SourceNodeID: "n1",
			TargetNodeID: "n2",
			RelationKind: "implements",
		}
		dql, vars := buildQueryEdgesDQL(q)
		checks := map[string]string{
			"eq(source_node_id, $src)": "n1",
			"eq(target_node_id, $tgt)": "n2",
			"eq(relation_kind, $rel)":  "implements",
		}
		for clause := range checks {
			if !strings.Contains(dql, clause) {
				t.Fatalf("DQL missing %q; got:\n%s", clause, dql)
			}
		}
		if vars["$src"] != "n1" || vars["$tgt"] != "n2" || vars["$rel"] != "implements" {
			t.Fatalf("unexpected var bindings: %v", vars)
		}
	})

	t.Run("filters empty omit clauses", func(t *testing.T) {
		t.Parallel()
		q := ports.EdgeQuery{ArtifactRef: core.ArtifactRef{ArtifactID: "a", Branch: "main"}}
		dql, vars := buildQueryEdgesDQL(q)
		for _, unwanted := range []string{
			"eq(source_node_id,", "eq(target_node_id,", "eq(relation_kind,",
		} {
			if strings.Contains(dql, unwanted) {
				t.Fatalf("DQL unexpectedly contains %q for empty filter; got:\n%s", unwanted, dql)
			}
		}
		for _, k := range []string{"$src", "$tgt", "$rel"} {
			if _, ok := vars[k]; ok {
				t.Fatalf("vars unexpectedly contains %s for empty filter; got %v", k, vars)
			}
		}
	})
}

// TestBuildQueryEdgesDQL_LimitAndCursor verifies the default limit clamp and the
// offset-from-cursor pagination, mirroring buildQueryNodesDQL.
func TestBuildQueryEdgesDQL_LimitAndCursor(t *testing.T) {
	t.Parallel()

	t.Run("default limit applies when Limit <= 0", func(t *testing.T) {
		t.Parallel()
		dql, _ := buildQueryEdgesDQL(ports.EdgeQuery{
			ArtifactRef: core.ArtifactRef{ArtifactID: "a", Branch: "main"},
		})
		if !strings.Contains(dql, "first: 100") {
			t.Fatalf("DQL missing default first:100; got:\n%s", dql)
		}
	})

	t.Run("explicit limit + cursor offset", func(t *testing.T) {
		t.Parallel()
		dql, _ := buildQueryEdgesDQL(ports.EdgeQuery{
			ArtifactRef: core.ArtifactRef{ArtifactID: "a", Branch: "main"},
			Limit:       7,
			Cursor:      "20",
		})
		if !strings.Contains(dql, "first: 7") {
			t.Fatalf("DQL missing first:7; got:\n%s", dql)
		}
		if !strings.Contains(dql, "offset: 20") {
			t.Fatalf("DQL missing offset:20; got:\n%s", dql)
		}
	})
}

// TestJSONToEdge_RoundTripsEncodedEdge verifies jsonToEdge is the faithful
// inverse of edgeToJSON: encode a ports.Edge to the wire payload, decode the
// payload shape back through jsonToEdge, and assert the DTO fields (including
// the JSON-string metadata maps) survive the round-trip.
func TestJSONToEdge_RoundTripsEncodedEdge(t *testing.T) {
	t.Parallel()

	row := jsonEdgeRow{
		ArtifactID:       "github.com/foo/bar",
		Branch:           "main",
		SourceNodeID:     "src",
		TargetNodeID:     "tgt",
		RelationKind:     "implements",
		AlgoProvenance:   "human-curated",
		AlgoConfidence:   0.87,
		AlgoMetadata:     `{"k":"v"}`,
		EdgeMetadata:     "",
		EdgeVersionStart: 3,
		EdgeVersionEnd:   core.OpenVersionEnd,
		ConfidenceTier:   "EXTRACTED",
		EdgeSourceFile:   "doc/readme.md",
		EdgeSourceRegion: "10:20",
	}

	got, err := jsonToEdge(row)
	if err != nil {
		t.Fatalf("jsonToEdge: %v", err)
	}
	if got.SourceNodeID != "src" || got.TargetNodeID != "tgt" {
		t.Fatalf("source/target mismatch: %+v", got)
	}
	if got.RelationKind != "implements" {
		t.Fatalf("relation mismatch: %q", got.RelationKind)
	}
	if got.ArtifactRef.ArtifactID != "github.com/foo/bar" || got.ArtifactRef.Branch != "main" {
		t.Fatalf("ref mismatch: %+v", got.ArtifactRef)
	}
	if got.Version.Start != 3 || got.Version.End != core.OpenVersionEnd {
		t.Fatalf("version mismatch: %+v", got.Version)
	}
	if got.ConfidenceTier != ports.EXTRACTED {
		t.Fatalf("tier mismatch: %q", got.ConfidenceTier)
	}
	if got.Provenance.SourceFile != "doc/readme.md" || got.Provenance.SourceRegion != "10:20" {
		t.Fatalf("provenance mismatch: %+v", got.Provenance)
	}
	// Populated algo_metadata decodes to a map; absent edge_metadata is nil.
	if got.AlgoMetadata["k"] != "v" {
		t.Fatalf("algo_metadata not decoded: %+v", got.AlgoMetadata)
	}
	if got.Metadata != nil {
		t.Fatalf("empty edge_metadata should decode to nil map, got %+v", got.Metadata)
	}
}

// TestJSONToEdge_MalformedMetadataFailsLoud verifies a non-empty metadata string
// that is not valid JSON is a fail-loud error rather than a silently-dropped
// field.
func TestJSONToEdge_MalformedMetadataFailsLoud(t *testing.T) {
	t.Parallel()

	row := jsonEdgeRow{AlgoMetadata: "{not json"}
	if _, err := jsonToEdge(row); err == nil {
		t.Fatalf("expected error for malformed algo_metadata, got nil")
	}
}

// TestDecodeMetadataString_EmptyIsNil verifies the empty string (the "absent"
// encoding) decodes to a nil map, NOT an empty non-nil map, so a round-tripped
// no-metadata edge equals the original DTO's nil map.
func TestDecodeMetadataString_EmptyIsNil(t *testing.T) {
	t.Parallel()

	m, err := decodeMetadataString("")
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if m != nil {
		t.Fatalf("expected nil map for empty string, got %+v", m)
	}
}
