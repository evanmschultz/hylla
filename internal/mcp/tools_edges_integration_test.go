//go:build integration

// Package mcp integration test for QueryEdges direction filtering. It runs
// against a live DGraph standalone container (shared TestMain in
// neighborhood_scope_integration_test.go) and asserts that the real
// StoragePort.QueryEdges adapter returns server-side-filtered edges for
// SourceNodeID, TargetNodeID, and RelationKind predicates — behaviour that the
// unit fakeStorage no longer simulates.
package mcp

import (
	"context"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// TestIntegration_QueryEdges_DirectionFilters seeds a three-edge graph (two
// outgoing from "src", one incoming to "src") and asserts that QueryEdges with
// SourceNodeID returns only outgoing edges, TargetNodeID returns only incoming
// edges, and RelationKind narrows across both directions.
func TestIntegration_QueryEdges_DirectionFilters(t *testing.T) {
	requireMCPIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newMCPAdapter(ctx, t)
	ref := core.ArtifactRef{ArtifactID: "edges-filter-it", Branch: "main"}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{SourceURL: "https://example.com/edges"}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	// Seed nodes: src, tgt1, tgt2, upstream.
	nodes := []ports.Node{
		codeNode(ref, "src", "enriched"),
		codeNode(ref, "tgt1", "enriched"),
		codeNode(ref, "tgt2", "enriched"),
		codeNode(ref, "upstream", "enriched"),
	}
	if err := a.WriteNodes(ctx, nodes); err != nil {
		t.Fatalf("WriteNodes: %v", err)
	}

	// Edges:
	//   src  → tgt1  (calls)
	//   src  → tgt2  (implements)
	//   upstream → src (calls)
	edges := []ports.Edge{
		relEdge(ref, "src", "tgt1", "calls", ports.EXTRACTED),
		relEdge(ref, "src", "tgt2", "implements", ports.EXTRACTED),
		relEdge(ref, "upstream", "src", "calls", ports.EXTRACTED),
	}
	if err := a.WriteEdges(ctx, edges); err != nil {
		t.Fatalf("WriteEdges: %v", err)
	}

	t.Run("SourceNodeID returns only outgoing edges", func(t *testing.T) {
		got, err := a.QueryEdges(ctx, ports.EdgeQuery{
			ArtifactRef:  ref,
			SourceNodeID: "src",
		})
		if err != nil {
			t.Fatalf("QueryEdges(SourceNodeID=src): %v", err)
		}
		if len(got) != 2 {
			t.Fatalf("got %d edges, want 2 (src→tgt1, src→tgt2)", len(got))
		}
		for _, e := range got {
			if e.SourceNodeID != "src" {
				t.Errorf("edge source = %q, want src: %+v", e.SourceNodeID, e)
			}
		}
	})

	t.Run("TargetNodeID returns only incoming edges", func(t *testing.T) {
		got, err := a.QueryEdges(ctx, ports.EdgeQuery{
			ArtifactRef:  ref,
			TargetNodeID: "src",
		})
		if err != nil {
			t.Fatalf("QueryEdges(TargetNodeID=src): %v", err)
		}
		if len(got) != 1 {
			t.Fatalf("got %d edges, want 1 (upstream→src)", len(got))
		}
		if got[0].SourceNodeID != "upstream" || got[0].TargetNodeID != "src" {
			t.Errorf("unexpected edge: %+v", got[0])
		}
	})

	t.Run("RelationKind filters by relation across all directions", func(t *testing.T) {
		got, err := a.QueryEdges(ctx, ports.EdgeQuery{
			ArtifactRef:  ref,
			SourceNodeID: "src",
			RelationKind: "calls",
		})
		if err != nil {
			t.Fatalf("QueryEdges(src, calls): %v", err)
		}
		if len(got) != 1 {
			t.Fatalf("got %d edges, want 1 (src→tgt1 calls)", len(got))
		}
		if got[0].RelationKind != "calls" {
			t.Errorf("relation_kind = %q, want calls", got[0].RelationKind)
		}
		if got[0].TargetNodeID != "tgt1" {
			t.Errorf("target = %q, want tgt1", got[0].TargetNodeID)
		}
	})
}
