package main

import (
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/ports"
)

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
