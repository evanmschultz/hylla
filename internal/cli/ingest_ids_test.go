// Package cli provides tests for enrichment ID helpers.
package cli

import (
	"context"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// TestExtractIDs_DedupesAndSkipsEmpty verifies empty and duplicate IDs are removed.
func TestExtractIDs_DedupesAndSkipsEmpty(t *testing.T) {
	ids := extractIDs([]idRecord{
		{ID: "block-1"},
		{ID: " "},
		{ID: "block-1"},
		{ID: " pkg-1 "},
	})
	if len(ids) != 2 {
		t.Fatalf("expected 2 IDs, got %d", len(ids))
	}
	if ids[0] != "block-1" {
		t.Fatalf("expected first ID to be block-1, got %q", ids[0])
	}
	if ids[1] != "pkg-1" {
		t.Fatalf("expected second ID to be pkg-1, got %q", ids[1])
	}
}

// TestListIDsAtSnapshot_ParsesEnvelope verifies DQL envelope data is decoded.
func TestListIDsAtSnapshot_ParsesEnvelope(t *testing.T) {
	storage := &stubStorage{
		queryResponse: []byte(`{"data":{"blocks":[{"id":"b1"},{"id":"b2"}],"packages":[{"id":"p1"}],"projects":[{"id":"project:p1"}]}}`),
	}
	blocks, packages, projects, err := listIDsAtSnapshot(context.Background(), storage, core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"}, 2)
	if err != nil {
		t.Fatalf("listIDsAtSnapshot: %v", err)
	}
	if len(blocks) != 2 || blocks[0] != "b1" || blocks[1] != "b2" {
		t.Fatalf("unexpected block IDs: %v", blocks)
	}
	if len(packages) != 1 || packages[0] != "p1" {
		t.Fatalf("unexpected package IDs: %v", packages)
	}
	if len(projects) != 1 || projects[0] != "project:p1" {
		t.Fatalf("unexpected project IDs: %v", projects)
	}
	if storage.lastQuery == "" {
		t.Fatalf("expected snapshot query to be issued")
	}
	if want := `le(snapshot_start, 2) AND ge(snapshot_end, 2)`; !strings.Contains(storage.lastQuery, want) {
		t.Fatalf("expected query to contain %q, got %q", want, storage.lastQuery)
	}
}

// TestListIDsAtSnapshot_Errors verifies guardrail errors for invalid inputs.
func TestListIDsAtSnapshot_Errors(t *testing.T) {
	cases := []struct {
		name     string
		storage  ports.StoragePort
		repoRef  core.ArtifactRef
		snapshot int64
	}{
		{name: "nil storage", storage: nil, repoRef: core.ArtifactRef{ArtifactID: "example.com/test"}, snapshot: 1},
		{name: "empty repo", storage: &stubStorage{}, repoRef: core.ArtifactRef{}, snapshot: 1},
		{name: "empty snapshot", storage: &stubStorage{}, repoRef: core.ArtifactRef{ArtifactID: "example.com/test"}, snapshot: 0},
	}
	for _, testCase := range cases {
		testCase := testCase
		t.Run(testCase.name, func(t *testing.T) {
			if _, _, _, err := listIDsAtSnapshot(context.Background(), testCase.storage, testCase.repoRef, testCase.snapshot); err == nil {
				t.Fatalf("expected error for %s", testCase.name)
			}
		})
	}
}

// TestResolveEnrichmentIDs_UsesBatch verifies batch IDs short-circuit storage lookups.
func TestResolveEnrichmentIDs_UsesBatch(t *testing.T) {
	batch := core.StructuralBatch{
		Blocks: []core.Block{{ID: "b1"}, {ID: "b2"}},
		Packages: []core.Package{
			{ID: "p1"},
		},
		Projects: []core.Project{{ID: "project:example.com/test"}},
	}
	blocks, packages, projects, err := resolveEnrichmentIDs(context.Background(), &stubStorage{}, core.ArtifactRef{ArtifactID: "example.com/test"}, 0, batch, false)
	if err != nil {
		t.Fatalf("resolveEnrichmentIDs: %v", err)
	}
	if len(blocks) != 2 {
		t.Fatalf("expected 2 block IDs, got %d", len(blocks))
	}
	if len(packages) != 1 || packages[0] != "p1" {
		t.Fatalf("unexpected package IDs: %v", packages)
	}
	if len(projects) != 1 || projects[0] != "project:example.com/test" {
		t.Fatalf("unexpected project IDs: %v", projects)
	}
}

// TestResolveEnrichmentIDs_NoFallback verifies empty batches do not trigger full snapshot lookups by default.
func TestResolveEnrichmentIDs_NoFallback(t *testing.T) {
	storage := &stubStorage{
		queryResponse: []byte(`{"data":{"blocks":[{"id":"b1"}]}}`),
	}
	blocks, packages, projects, err := resolveEnrichmentIDs(context.Background(), storage, core.ArtifactRef{ArtifactID: "example.com/test", Branch: "main"}, 2, core.StructuralBatch{}, false)
	if err != nil {
		t.Fatalf("resolveEnrichmentIDs: %v", err)
	}
	if len(blocks)+len(packages)+len(projects) != 0 {
		t.Fatalf("expected empty IDs without fallback, got blocks=%v packages=%v projects=%v", blocks, packages, projects)
	}
	if storage.lastQuery != "" {
		t.Fatalf("expected no snapshot query when fallback is disabled")
	}
}
