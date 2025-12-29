// Package ports defines the interfaces that decouple core behavior from adapters.
package ports

import (
	"context"

	"github.com/evanmschultz/hylla/internal/core"
)

// GitDiffPort exposes repository diffs needed for incremental ingest planning.
type GitDiffPort interface {
	// Diff returns the file-level changes between two revisions.
	Diff(ctx context.Context, repoRoot, fromRev, toRev string) (core.Diff, error)
}
