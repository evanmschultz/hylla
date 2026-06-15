//go:build integration

// Package dgraph_test — blobref_integration_test.go exercises the SPEC §6.6.6
// lossless storage round-trip against a live DGraph container: a node carrying
// a universal NodeCore.RawBlob and a doc.* node carrying a DocNodeExt.PageImage
// + PageIndex must survive WriteNode → ReadNode with their refs intact (the
// bytes never live in DGraph — only the JSON-encoded BlobRef predicate). It
// also asserts StoragePort.ListArtifacts returns the distinct refs after two
// artifacts are written.
//
// Shares the package-level TestMain / sharedDgraphEndpoint / requireIntegration
// / newAdapter / sampleNode helpers from integration_test.go.
//
// Authoritative source: SPEC §6.6.6.
package dgraph_test

import (
	"context"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// TestIntegration_RawBlob_RoundTrip writes a code node carrying a universal
// NodeCore.RawBlob, reads it back, and asserts the ref survives losslessly.
func TestIntegration_RawBlob_RoundTrip(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newAdapter(ctx, t, sharedDgraphEndpoint)
	ref := core.ArtifactRef{ArtifactID: "github.com/example/rawblob", Branch: "main"}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{IngestTimestamp: time.Now().UTC()}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	rawRef := ports.BlobRef{
		Hash:        "abc123def4567890abc123def4567890abc123def4567890abc123def4567890",
		ContentType: "application/pdf",
		ByteLen:     4096,
	}
	node := sampleNode(ref, "with-raw-blob", 1)
	node.Core.RawBlob = &rawRef

	if err := a.WriteNode(ctx, node); err != nil {
		t.Fatalf("WriteNode: %v", err)
	}

	got, err := a.ReadNode(ctx, ref, "with-raw-blob")
	if err != nil {
		t.Fatalf("ReadNode: %v", err)
	}
	if got.Core.RawBlob == nil {
		t.Fatalf("ReadNode: RawBlob is nil, want non-nil")
	}
	if *got.Core.RawBlob != rawRef {
		t.Fatalf("ReadNode: RawBlob = %+v, want %+v", *got.Core.RawBlob, rawRef)
	}
}

// TestIntegration_PageImage_RoundTrip writes a doc.* node carrying a
// DocNodeExt.PageImage + PageIndex, reads it back, and asserts both survive.
func TestIntegration_PageImage_RoundTrip(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newAdapter(ctx, t, sharedDgraphEndpoint)
	ref := core.ArtifactRef{ArtifactID: "github.com/example/pageimage", Branch: "main"}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{IngestTimestamp: time.Now().UTC()}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	pageRef := ports.BlobRef{
		Hash:        "0011223344556677889900112233445566778899001122334455667788990011",
		ContentType: "image/png",
		ByteLen:     2048,
	}
	docNode := ports.Node{
		Core: ports.NodeCore{
			ID:          "doc-page-3",
			ArtifactRef: ref,
			Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
			Kind:        "doc.Page",
			Content:     "page three text",
		},
		DocExt: &ports.DocNodeExt{
			HeadingLevel: 0,
			PageImage:    &pageRef,
			PageIndex:    3,
		},
	}

	if err := a.WriteNode(ctx, docNode); err != nil {
		t.Fatalf("WriteNode doc: %v", err)
	}

	got, err := a.ReadNode(ctx, ref, "doc-page-3")
	if err != nil {
		t.Fatalf("ReadNode: %v", err)
	}
	if got.DocExt == nil {
		t.Fatalf("ReadNode: DocExt is nil, want non-nil")
	}
	if got.DocExt.PageImage == nil {
		t.Fatalf("ReadNode: PageImage is nil, want non-nil")
	}
	if *got.DocExt.PageImage != pageRef {
		t.Fatalf("ReadNode: PageImage = %+v, want %+v", *got.DocExt.PageImage, pageRef)
	}
	if got.DocExt.PageIndex != 3 {
		t.Fatalf("ReadNode: PageIndex = %d, want 3", got.DocExt.PageIndex)
	}
}

// TestIntegration_ListArtifacts_ReturnsDistinctRefs writes nodes under two
// distinct artifact refs and asserts ListArtifacts returns both distinct refs.
func TestIntegration_ListArtifacts_ReturnsDistinctRefs(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newAdapter(ctx, t, sharedDgraphEndpoint)

	refA := core.ArtifactRef{ArtifactID: "github.com/example/list-a", Branch: "main"}
	refB := core.ArtifactRef{ArtifactID: "github.com/example/list-b", Branch: "main"}
	for _, r := range []core.ArtifactRef{refA, refB} {
		if err := a.UpsertArtifact(ctx, r, ports.ArtifactMeta{IngestTimestamp: time.Now().UTC()}); err != nil {
			t.Fatalf("UpsertArtifact %s: %v", r.ArtifactID, err)
		}
	}
	// Two nodes under refA (to prove dedup) and one under refB.
	if err := a.WriteNode(ctx, sampleNode(refA, "la-1", 1)); err != nil {
		t.Fatalf("WriteNode la-1: %v", err)
	}
	if err := a.WriteNode(ctx, sampleNode(refA, "la-2", 1)); err != nil {
		t.Fatalf("WriteNode la-2: %v", err)
	}
	if err := a.WriteNode(ctx, sampleNode(refB, "lb-1", 1)); err != nil {
		t.Fatalf("WriteNode lb-1: %v", err)
	}

	refs, err := a.ListArtifacts(ctx)
	if err != nil {
		t.Fatalf("ListArtifacts: %v", err)
	}

	// Assert both refs are present and each appears exactly once.
	counts := map[core.ArtifactRef]int{}
	for _, r := range refs {
		counts[r]++
	}
	if counts[refA] != 1 {
		t.Fatalf("ListArtifacts: refA count = %d, want 1 (distinct); all refs: %+v", counts[refA], refs)
	}
	if counts[refB] != 1 {
		t.Fatalf("ListArtifacts: refB count = %d, want 1 (distinct); all refs: %+v", counts[refB], refs)
	}
}
