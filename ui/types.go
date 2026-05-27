package main

import (
	"time"

	"github.com/evanmschultz/hylla/internal/ports"
)

// ArtifactDTO is the Wails/JSON wire type for artifact metadata returned by
// App.GetArtifact. It isolates the internal ports.ArtifactMeta shape from
// the frontend binding by providing explicit JSON field tags with camelCase
// wire names compatible with FE binding and ArtifactRow placeholder fallback.
type ArtifactDTO struct {
	// SourceURL is the canonical URL for the artifact's source.
	SourceURL string `json:"sourceURL"`

	// IngestTimestamp is the wall-clock time at which this artifact was
	// ingested, formatted as RFC3339. Empty string if the timestamp is zero.
	IngestTimestamp string `json:"ingestTimestamp"`

	// ContentHash is a content-addressed hash of the artifact's source at
	// ingest time (e.g. a Git commit SHA or a file-content SHA-256).
	ContentHash string `json:"contentHash"`

	// Description is a human-readable description of the artifact. Optional.
	Description string `json:"description"`
}

// dtoFromMeta converts a ports.ArtifactMeta into an ArtifactDTO suitable for
// Wails/JSON marshaling. Non-zero IngestTimestamp is formatted as RFC3339;
// zero IngestTimestamp is mapped to an empty string so FE binding can coerce
// '' to undefined for ArtifactRow's placeholder fallback.
func dtoFromMeta(meta ports.ArtifactMeta) ArtifactDTO {
	dto := ArtifactDTO{
		SourceURL:   meta.SourceURL,
		ContentHash: meta.ContentHash,
		Description: meta.Description,
	}

	if meta.IngestTimestamp.IsZero() {
		dto.IngestTimestamp = ""
	} else {
		dto.IngestTimestamp = meta.IngestTimestamp.Format(time.RFC3339)
	}

	return dto
}
