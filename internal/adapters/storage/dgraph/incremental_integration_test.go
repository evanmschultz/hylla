//go:build integration

// Package dgraph_test — incremental_integration_test.go exercises the
// StoragePort.DeleteNodesByFilePath eviction primitive against a live DGraph
// standalone container (shared via the TestMain in integration_test.go).
//
// The method backs incremental re-ingest: before re-writing the nodes of a
// changed file (or dropping the nodes of a removed file), the runner evicts the
// stale rows for that file_path. The load-bearing risk this test guards is the
// type(Node) filter — file_path is a schema-global predicate in DGraph and Edge
// provenance rows may also carry it, so an unfiltered eq(file_path) delete would
// cascade onto edges. The test seeds two files plus an edge, evicts ONE file,
// and asserts: that file's nodes are gone, the other file's nodes survive, and
// the edge survives (proving the type(Node) scoping).
//
// Build tag `integration` + HYLLA_INTEGRATION=1 gate (see integration_test.go)
// keep this out of the default `mage check`; it runs under `mage integration`.
package dgraph_test

import (
	"context"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// nodeWithFilePath returns a code.File node carrying the given file_path so the
// DeleteNodesByFilePath query has a concrete predicate value to match on. Built
// from sampleNode then overridden so the locator bundle stays valid.
func nodeWithFilePath(ref core.ArtifactRef, id, filePath string, versionStart int64) ports.Node {
	n := sampleNode(ref, id, versionStart)
	n.Core.FilePath = filePath
	return n
}

// TestIntegration_DeleteNodesByFilePath_EvictsOnlyTargetFileNodes proves the
// incremental-re-ingest eviction contract against live DGraph:
//
//   - Two files' nodes (fileA: a-1, a-2 ; fileB: b-1) plus an edge a-1 -> b-1.
//   - DeleteNodesByFilePath(ref, [fileA]) is issued.
//   - fileA's nodes (a-1, a-2) are GONE; fileB's node (b-1) SURVIVES; the edge
//     a-1 -> b-1 SURVIVES (the type(Node) filter never touched the Edge row).
func TestIntegration_DeleteNodesByFilePath_EvictsOnlyTargetFileNodes(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newAdapter(ctx, t, sharedDgraphEndpoint)

	ref := core.ArtifactRef{ArtifactID: "github.com/example/incremental-evict", Branch: "main"}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{IngestTimestamp: time.Now().UTC()}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	const fileA = "src/a.go"
	const fileB = "src/b.go"

	// Seed fileA nodes (a-1, a-2), fileB node (b-1).
	for _, n := range []ports.Node{
		nodeWithFilePath(ref, "a-1", fileA, 1),
		nodeWithFilePath(ref, "a-2", fileA, 1),
		nodeWithFilePath(ref, "b-1", fileB, 1),
	} {
		if err := a.WriteNode(ctx, n); err != nil {
			t.Fatalf("WriteNode %s: %v", n.Core.ID, err)
		}
	}

	// Seed an edge a-1 -> b-1. Edge.Provenance.SourceFile carries fileA so this
	// row ALSO has a file_path predicate value — the exact collateral-delete
	// hazard the type(Node) filter must avoid.
	edge := sampleEdge(ref, "a-1", "b-1", 1)
	edge.ConfidenceTier = ports.INFERRED
	edge.RelationKind = "references"
	edge.Provenance = ports.EdgeProvenance{SourceFile: fileA, SourceRegion: "0-10"}
	if err := a.WriteEdge(ctx, edge); err != nil {
		t.Fatalf("WriteEdge a-1->b-1: %v", err)
	}

	// Evict ONLY fileA.
	if err := a.DeleteNodesByFilePath(ctx, ref, []string{fileA}); err != nil {
		t.Fatalf("DeleteNodesByFilePath: %v", err)
	}

	// fileA's nodes must be gone.
	for _, id := range []string{"a-1", "a-2"} {
		if _, err := a.ReadNode(ctx, ref, id); err == nil {
			t.Fatalf("ReadNode %s: got nil error after eviction, want ErrArtifactNotFound", id)
		}
	}

	// fileB's node must survive.
	if _, err := a.ReadNode(ctx, ref, "b-1"); err != nil {
		t.Fatalf("ReadNode b-1: got %v after evicting fileA, want survival", err)
	}

	// The edge a-1 -> b-1 must survive — the type(Node) filter scoped the delete
	// to nodes alone and never matched the Edge row despite its file_path value.
	edges, err := a.QueryEdges(ctx, ports.EdgeQuery{ArtifactRef: ref, SourceNodeID: "a-1"})
	if err != nil {
		t.Fatalf("QueryEdges after eviction: %v", err)
	}
	if len(edges) != 1 {
		t.Fatalf("edge survival: got %d edges from a-1, want 1 (the type(Node) filter must not delete edges)", len(edges))
	}
	if edges[0].TargetNodeID != "b-1" {
		t.Fatalf("edge survival: got target %q, want b-1", edges[0].TargetNodeID)
	}
}

// TestIntegration_DeleteNodesByFilePath_EmptySet_NoOp asserts the empty-set
// short-circuit: passing no file paths deletes nothing and returns nil, so a
// no-change re-ingest never issues a destructive wipe.
func TestIntegration_DeleteNodesByFilePath_EmptySet_NoOp(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newAdapter(ctx, t, sharedDgraphEndpoint)

	ref := core.ArtifactRef{ArtifactID: "github.com/example/incremental-empty", Branch: "main"}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{IngestTimestamp: time.Now().UTC()}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}
	if err := a.WriteNode(ctx, nodeWithFilePath(ref, "keep-1", "src/keep.go", 1)); err != nil {
		t.Fatalf("WriteNode keep-1: %v", err)
	}

	if err := a.DeleteNodesByFilePath(ctx, ref, nil); err != nil {
		t.Fatalf("DeleteNodesByFilePath(nil): got %v, want nil no-op", err)
	}
	if _, err := a.ReadNode(ctx, ref, "keep-1"); err != nil {
		t.Fatalf("ReadNode keep-1 after empty-set delete: got %v, want survival", err)
	}
}
