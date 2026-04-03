// Package pipeline orchestrates structural ingest and enrichment runs.
package pipeline

import (
	"context"
	"fmt"
	"sort"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/enrichment"
	"github.com/evanmschultz/hylla/internal/ingest/structural"
)

// Runner coordinates the structural and enrichment phases for a repo snapshot.
type Runner struct {
	structural *structural.Runner
	enrichment *enrichment.Service
}

// Request bundles structural and enrichment settings for a pipeline run.
type Request struct {
	RepoRoot   string             // RepoRoot is the local path to the repository root.
	FromRev    string             // FromRev is the starting revision for diffing.
	ToRev      string             // ToRev is the ending revision for diffing.
	Structural structural.Request // Structural configures the structural ingest phase.
	Enrichment enrichment.Request // Enrichment configures the enrichment phase.
}

// NewRunner constructs a pipeline runner with required dependencies.
func NewRunner(structuralRunner *structural.Runner, enrichmentService *enrichment.Service) (*Runner, error) {
	if structuralRunner == nil {
		return nil, fmt.Errorf("structural runner is nil")
	}
	if enrichmentService == nil {
		return nil, fmt.Errorf("enrichment service is nil")
	}
	return &Runner{structural: structuralRunner, enrichment: enrichmentService}, nil
}

// Run executes structural ingest, seeds tasks, and runs enrichment.
func (r *Runner) Run(ctx context.Context, req Request) error {
	if r == nil {
		return fmt.Errorf("runner is nil")
	}
	if req.Structural.ArtifactRef.ArtifactID == "" {
		return fmt.Errorf("structural artifact_ref is empty")
	}
	if req.Structural.ArtifactRef != req.Enrichment.ArtifactRef {
		return fmt.Errorf("artifact_ref mismatch between structural and enrichment")
	}
	if req.Structural.RunID == "" || req.Structural.RunID != req.Enrichment.RunID {
		return fmt.Errorf("run_id mismatch between structural and enrichment")
	}
	if req.Structural.Snapshot.Start == 0 || req.Structural.Snapshot.Start != req.Enrichment.VersionStart {
		return fmt.Errorf("version_start mismatch between structural and enrichment")
	}

	batch, err := r.structural.IngestRangeWithBatch(ctx, req.RepoRoot, req.FromRev, req.ToRev, req.Structural)
	if err != nil {
		return err
	}

	blockIDs, packageIDs, projectIDs := batchIDs(batch)
	if err := r.enrichment.CreateTasks(ctx, enrichment.CreateTasksRequest{
		ArtifactRef:  req.Enrichment.ArtifactRef,
		RunID:        req.Enrichment.RunID,
		VersionStart: req.Enrichment.VersionStart,
		BlockIDs:     blockIDs,
		PackageIDs:   packageIDs,
		ProjectIDs:   projectIDs,
	}); err != nil {
		return err
	}

	_, err = r.enrichment.Run(ctx, req.Enrichment)
	return err
}

// batchIDs returns stable, de-duplicated IDs for tasks seeded from a batch.
func batchIDs(batch core.StructuralBatch) ([]string, []string, []string) {
	blockSet := make(map[string]struct{})
	packageSet := make(map[string]struct{})
	projectSet := make(map[string]struct{})

	for _, block := range batch.Blocks {
		if block.ID != "" {
			blockSet[block.ID] = struct{}{}
		}
	}
	for _, pkg := range batch.Packages {
		if pkg.ID != "" {
			packageSet[pkg.ID] = struct{}{}
		}
	}
	for _, project := range batch.Projects {
		if project.ID != "" {
			projectSet[project.ID] = struct{}{}
		}
	}

	blockIDs := setKeys(blockSet)
	packageIDs := setKeys(packageSet)
	projectIDs := setKeys(projectSet)
	return blockIDs, packageIDs, projectIDs
}

// setKeys returns sorted keys for a string set.
func setKeys(values map[string]struct{}) []string {
	keys := make([]string, 0, len(values))
	for key := range values {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}
