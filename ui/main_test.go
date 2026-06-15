package main

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/service/artifact"
)

// ─── dtoFromMeta tests ────────────────────────────────────────────────────────

func TestDtoFromMeta_NonZeroIngestTimestamp_FormatsRFC3339(t *testing.T) {
	timestamp := time.Date(2026, 5, 26, 15, 30, 45, 0, time.UTC)
	meta := ports.ArtifactMeta{
		SourceURL:       "https://github.com/evanmschultz/hylla",
		IngestTimestamp: timestamp,
		ContentHash:     "abc123def456",
		Description:     "Test artifact",
	}

	dto := dtoFromMeta(meta)

	if dto.SourceURL != "https://github.com/evanmschultz/hylla" {
		t.Errorf("expected SourceURL %q, got %q", "https://github.com/evanmschultz/hylla", dto.SourceURL)
	}
	if dto.ContentHash != "abc123def456" {
		t.Errorf("expected ContentHash %q, got %q", "abc123def456", dto.ContentHash)
	}
	if dto.Description != "Test artifact" {
		t.Errorf("expected Description %q, got %q", "Test artifact", dto.Description)
	}

	expectedTime := "2026-05-26T15:30:45Z"
	if dto.IngestTimestamp != expectedTime {
		t.Errorf("expected IngestTimestamp %q, got %q", expectedTime, dto.IngestTimestamp)
	}
}

func TestDtoFromMeta_ZeroIngestTimestamp_ReturnsEmptyString(t *testing.T) {
	meta := ports.ArtifactMeta{
		SourceURL:       "https://github.com/evanmschultz/hylla",
		IngestTimestamp: time.Time{}, // zero value
		ContentHash:     "xyz789",
		Description:     "Another test",
	}

	dto := dtoFromMeta(meta)

	if dto.SourceURL != "https://github.com/evanmschultz/hylla" {
		t.Errorf("expected SourceURL %q, got %q", "https://github.com/evanmschultz/hylla", dto.SourceURL)
	}
	if dto.ContentHash != "xyz789" {
		t.Errorf("expected ContentHash %q, got %q", "xyz789", dto.ContentHash)
	}
	if dto.Description != "Another test" {
		t.Errorf("expected Description %q, got %q", "Another test", dto.Description)
	}

	if dto.IngestTimestamp != "" {
		t.Errorf("expected IngestTimestamp to be empty string, got %q", dto.IngestTimestamp)
	}
}

func TestDtoFromMeta_AllFieldsCopyVerbatim(t *testing.T) {
	timestamp := time.Date(2025, 12, 25, 10, 20, 30, 0, time.UTC)
	meta := ports.ArtifactMeta{
		SourceURL:       "https://example.com/repo",
		IngestTimestamp: timestamp,
		ContentHash:     "sha256:fedcba9876543210",
		Description:     "Holiday release artifact",
	}

	dto := dtoFromMeta(meta)

	if dto.SourceURL != meta.SourceURL {
		t.Errorf("SourceURL not copied: expected %q, got %q", meta.SourceURL, dto.SourceURL)
	}
	if dto.ContentHash != meta.ContentHash {
		t.Errorf("ContentHash not copied: expected %q, got %q", meta.ContentHash, dto.ContentHash)
	}
	if dto.Description != meta.Description {
		t.Errorf("Description not copied: expected %q, got %q", meta.Description, dto.Description)
	}

	expectedTime := "2025-12-25T10:20:30Z"
	if dto.IngestTimestamp != expectedTime {
		t.Errorf("IngestTimestamp not formatted correctly: expected %q, got %q", expectedTime, dto.IngestTimestamp)
	}
}

// ─── SearchNodes tests ───────────────────────────────────────────────────────

// seededNodesForSearch returns a small slice of ports.Node fixtures covering
// multiple kinds and Summary fields for SearchNodes filter tests.
func seededNodesForSearch(ref core.ArtifactRef) []ports.Node {
	return []ports.Node{
		{
			Core: ports.NodeCore{
				ID:          "internal/core.ArtifactRef",
				ArtifactRef: ref,
				Kind:        "code.Type",
				Summary:     "ArtifactRef identifies an artifact and branch.",
			},
			CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
		},
		{
			Core: ports.NodeCore{
				ID:          "internal/ports.StoragePort",
				ArtifactRef: ref,
				Kind:        "code.Interface",
				Summary:     "StoragePort is the hexagonal boundary for storage.",
			},
			CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
		},
		{
			Core: ports.NodeCore{
				ID:          "README.md",
				ArtifactRef: ref,
				Kind:        "doc.File",
				Summary:     "Top-level documentation for Hylla.",
			},
			DocExt: &ports.DocNodeExt{},
		},
	}
}

func TestSearchNodes_MatchesByID_CaseInsensitive(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}
	fake := &ports.FakeStorage{
		QueryNodesResult: seededNodesForSearch(ref),
	}
	app := NewApp(artifact.New(fake), fake)

	results, err := app.SearchNodes(context.Background(), "artifact", "github.com/evanmschultz/hylla", "main")
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	// "artifact" matches Core.ID "internal/core.ArtifactRef" and Core.Summary of
	// the second node ("StoragePort is the hexagonal boundary for storage." does not
	// contain "artifact"). Also matches the first node's Summary.
	// We expect at least 1 result; test that "internal/core.ArtifactRef" is present.
	found := false
	for _, r := range results {
		if r.Id == "internal/core.ArtifactRef" {
			found = true
		}
	}
	if !found {
		t.Errorf("expected result with id %q, got %v", "internal/core.ArtifactRef", results)
	}
}

func TestSearchNodes_MatchesBySummary(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}
	fake := &ports.FakeStorage{
		QueryNodesResult: seededNodesForSearch(ref),
	}
	app := NewApp(artifact.New(fake), fake)

	// "hexagonal" only appears in the Summary of the StoragePort node.
	results, err := app.SearchNodes(context.Background(), "hexagonal", "github.com/evanmschultz/hylla", "main")
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(results) != 1 {
		t.Fatalf("expected 1 result, got %d: %v", len(results), results)
	}
	if results[0].Id != "internal/ports.StoragePort" {
		t.Errorf("expected result id %q, got %q", "internal/ports.StoragePort", results[0].Id)
	}
}

func TestSearchNodes_NoMatch_ReturnsEmptySlice(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}
	fake := &ports.FakeStorage{
		QueryNodesResult: seededNodesForSearch(ref),
	}
	app := NewApp(artifact.New(fake), fake)

	results, err := app.SearchNodes(context.Background(), "xyznotfound", "github.com/evanmschultz/hylla", "main")
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(results) != 0 {
		t.Errorf("expected empty results, got %v", results)
	}
}

func TestSearchNodes_StorageError_PropagatesUnchanged(t *testing.T) {
	fake := &ports.FakeStorage{
		QueryNodesErr: ports.ErrArtifactNotFound,
	}
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), "anything", "github.com/example/repo", "main")
	if err == nil {
		t.Fatal("expected error, got nil")
	}
	// errors.Is must find the sentinel.
	if !isArtifactNotFound(err) {
		t.Errorf("expected ErrArtifactNotFound in chain, got %v", err)
	}
}

func TestSearchNodes_ValidationRejectsEmptyQuery(t *testing.T) {
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), "", "github.com/example/repo", "main")
	if err == nil {
		t.Fatal("expected error for empty query, got nil")
	}
}

func TestSearchNodes_ValidationRejectsWhitespaceQuery(t *testing.T) {
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), " trimme ", "github.com/example/repo", "main")
	if err == nil {
		t.Fatal("expected error for query with surrounding whitespace, got nil")
	}
}

func TestSearchNodes_ValidationRejectsEmptyArtifactID(t *testing.T) {
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), "foo", "", "main")
	if err == nil {
		t.Fatal("expected error for empty artifactID, got nil")
	}
}

func TestSearchNodes_ValidationRejectsWhitespaceArtifactID(t *testing.T) {
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), "foo", " github.com/example/repo ", "main")
	if err == nil {
		t.Fatal("expected error for artifactID with surrounding whitespace, got nil")
	}
}

func TestSearchNodes_ValidationRejectsEmptyBranch(t *testing.T) {
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), "foo", "github.com/example/repo", "")
	if err == nil {
		t.Fatal("expected error for empty branch, got nil")
	}
}

func TestSearchNodes_ValidationRejectsWhitespaceBranch(t *testing.T) {
	fake := ports.NewFakeStorage()
	app := NewApp(artifact.New(fake), fake)

	_, err := app.SearchNodes(context.Background(), "foo", "github.com/example/repo", " main ")
	if err == nil {
		t.Fatal("expected error for branch with surrounding whitespace, got nil")
	}
}

func TestSearchNodes_ResultDTOShape(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}
	fake := &ports.FakeStorage{
		QueryNodesResult: seededNodesForSearch(ref),
	}
	app := NewApp(artifact.New(fake), fake)

	results, err := app.SearchNodes(context.Background(), "StoragePort", "github.com/evanmschultz/hylla", "main")
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(results) != 1 {
		t.Fatalf("expected 1 result, got %d", len(results))
	}
	r := results[0]
	if r.Id != "internal/ports.StoragePort" {
		t.Errorf("Id: expected %q, got %q", "internal/ports.StoragePort", r.Id)
	}
	if r.Title != "internal/ports.StoragePort" {
		t.Errorf("Title: expected %q, got %q", "internal/ports.StoragePort", r.Title)
	}
	if r.Source != "github.com/evanmschultz/hylla@main" {
		t.Errorf("Source: expected %q, got %q", "github.com/evanmschultz/hylla@main", r.Source)
	}
	if r.Kind != "code.Interface" {
		t.Errorf("Kind: expected %q, got %q", "code.Interface", r.Kind)
	}
	if r.Score != 1.0 {
		t.Errorf("Score: expected 1.0, got %f", r.Score)
	}
	if r.Summary == "" {
		t.Error("Summary: expected non-empty for node with Summary set")
	}
}

// isArtifactNotFound is a thin helper so the test package can import errors
// without a direct import cycle; it uses the standard errors package available
// to the ui package.
func isArtifactNotFound(err error) bool {
	return errors.Is(err, ports.ErrArtifactNotFound)
}
