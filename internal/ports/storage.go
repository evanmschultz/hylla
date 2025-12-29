// Package ports defines the interfaces that decouple core behavior from adapters.
package ports

import (
	"context"

	"github.com/evanmschultz/hylla/internal/core"
)

// StoragePort persists and queries structural data in the backing store.
type StoragePort interface {
	// InstallSchema applies the canonical schema to the backing store.
	InstallSchema(ctx context.Context) error
	// WriteStructural persists a single structural batch for a run.
	WriteStructural(ctx context.Context, batch core.StructuralBatch) error
	// DeleteRun removes staged data for the given repo_ref and run id.
	DeleteRun(ctx context.Context, repoRef core.RepoRef, runID string) error
	// DeleteFilePaths removes block data for the given repo_ref and file paths.
	DeleteFilePaths(ctx context.Context, repoRef core.RepoRef, paths []string) error
}
