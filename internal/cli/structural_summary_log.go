// Package cli wires CLI commands to application services.
package cli

import (
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/structural"
	"github.com/evanmschultz/hylla/internal/ports"
)

// logStructuralMaterializationSummary reports the structural scope that will feed post-structural work.
func logStructuralMaterializationSummary(logger ports.Logger, artifactRef core.ArtifactRef, runID string, summary structural.MaterializationSummary) {
	if logger == nil {
		return
	}
	logger.Info(
		"structural scope ready",
		"artifact_ref", artifactRef.String(),
		"run_id", runID,
		"metadata_touched", summary.MetadataTouched.Total(),
		"rows_reopened", summary.Persisted.Total(),
		"metadata_only", summary.MetadataOnly.Total(),
		"definition_changed", summary.DefinitionChanged.Total(),
	)
}
