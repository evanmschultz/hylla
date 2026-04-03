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
	// Query executes a read-only DQL query with optional variables.
	Query(ctx context.Context, query string, vars map[string]string) ([]byte, error)
	// WriteStructural persists a single structural batch for a run.
	WriteStructural(ctx context.Context, batch core.StructuralBatch) error
	// LookupProjects returns latest project metadata for the provided IDs.
	LookupProjects(ctx context.Context, artifactRef core.ArtifactRef, ids []string) (map[string]core.NodeMetadata, error)
	// LookupProjectsIntroduced returns earliest introduced metadata for projects, including closed nodes.
	LookupProjectsIntroduced(ctx context.Context, artifactRef core.ArtifactRef, ids []string) (map[string]core.NodeMetadata, error)
	// PreviousSnapshot resolves the prior ingested snapshot for the artifact_ref.
	PreviousSnapshot(ctx context.Context, artifactRef core.ArtifactRef, currentStart int64) (int64, error)
	// LookupPackages returns latest package metadata for the provided IDs.
	LookupPackages(ctx context.Context, artifactRef core.ArtifactRef, ids []string) (map[string]core.NodeMetadata, error)
	// LookupPackagesIntroduced returns earliest introduced metadata for packages, including closed nodes.
	LookupPackagesIntroduced(ctx context.Context, artifactRef core.ArtifactRef, ids []string) (map[string]core.NodeMetadata, error)
	// PackageIDsForFilePaths returns open package IDs containing blocks at the given file paths.
	PackageIDsForFilePaths(ctx context.Context, artifactRef core.ArtifactRef, paths []string) ([]string, error)
	// EmptyPackageIDs returns the subset of package IDs with no open blocks remaining.
	EmptyPackageIDs(ctx context.Context, artifactRef core.ArtifactRef, packageIDs []string) ([]string, error)
	// ProjectIDsForPackageIDs returns project IDs for the provided package IDs.
	ProjectIDsForPackageIDs(ctx context.Context, artifactRef core.ArtifactRef, packageIDs []string) ([]string, error)
	// EmptyProjectIDs returns the subset of project IDs with no open packages remaining.
	EmptyProjectIDs(ctx context.Context, artifactRef core.ArtifactRef, projectIDs []string) ([]string, error)
	// LookupBlocks returns latest block metadata for the provided IDs.
	LookupBlocks(ctx context.Context, artifactRef core.ArtifactRef, ids []string) (map[string]core.NodeMetadata, error)
	// LookupBlocksIntroduced returns earliest introduced metadata for blocks, including closed nodes.
	LookupBlocksIntroduced(ctx context.Context, artifactRef core.ArtifactRef, ids []string) (map[string]core.NodeMetadata, error)
	// LoadOpenStructuralBatch returns the currently open structural rows and outgoing edges for the requested IDs.
	LoadOpenStructuralBatch(ctx context.Context, artifactRef core.ArtifactRef, blockIDs []string, packageIDs []string, projectIDs []string) (core.StructuralBatch, error)
	// TouchOpenStructuralMetadata updates latest-commit and commit-membership metadata for live structural rows.
	// When all ID slices are empty, the implementation should touch every current open row for the artifact_ref.
	// The returned counts report how many project, package, and block rows were touched.
	TouchOpenStructuralMetadata(ctx context.Context, artifactRef core.ArtifactRef, latestCommit string, projectIDs []string, packageIDs []string, blockIDs []string) (int, int, int, error)
	// CloseProjects closes open project nodes by ID with semver, snapshot, and commit-time end bounds before currentStart.
	CloseProjects(ctx context.Context, artifactRef core.ArtifactRef, ids []string, versionEnd int64, snapshotEnd int64, commitTimestampEnd int64, currentStart int64) error
	// CloseProjectsDefinition closes project definitions by ID with semver, snapshot, and commit-time end bounds before currentStart.
	CloseProjectsDefinition(ctx context.Context, artifactRef core.ArtifactRef, ids []string, definitionVersionEnd int64, definitionSnapshotEnd int64, definitionCommitEnd string, commitTimestampEnd int64, currentStart int64) error
	// ClosePackages closes open package nodes by ID with semver, snapshot, and commit-time end bounds before currentStart.
	ClosePackages(ctx context.Context, artifactRef core.ArtifactRef, ids []string, versionEnd int64, snapshotEnd int64, commitTimestampEnd int64, currentStart int64) error
	// ClosePackagesDefinition closes package definitions by ID with semver, snapshot, and commit-time end bounds before currentStart.
	ClosePackagesDefinition(ctx context.Context, artifactRef core.ArtifactRef, ids []string, definitionVersionEnd int64, definitionSnapshotEnd int64, definitionCommitEnd string, commitTimestampEnd int64, currentStart int64) error
	// CloseBlocks closes open block nodes by ID with semver, snapshot, and commit-time end bounds before currentStart.
	CloseBlocks(ctx context.Context, artifactRef core.ArtifactRef, ids []string, versionEnd int64, snapshotEnd int64, commitTimestampEnd int64, currentStart int64) error
	// CloseBlocksDefinition closes block definitions by ID with semver, snapshot, and commit-time end bounds before currentStart.
	CloseBlocksDefinition(ctx context.Context, artifactRef core.ArtifactRef, ids []string, definitionVersionEnd int64, definitionSnapshotEnd int64, definitionCommitEnd string, commitTimestampEnd int64, currentStart int64) error
	// DeleteRun removes staged data for the given artifact_ref and run id.
	DeleteRun(ctx context.Context, artifactRef core.ArtifactRef, runID string) error
	// CloseFilePaths closes block nodes for the given artifact_ref and file paths with semver, snapshot, and commit-time end bounds.
	CloseFilePaths(ctx context.Context, artifactRef core.ArtifactRef, paths []string, versionEnd int64, snapshotEnd int64, commitTimestampEnd int64) error
	// CloseFilePathsDefinition closes definition metadata for block nodes at the given file paths with semver, snapshot, and commit-time end bounds.
	CloseFilePathsDefinition(ctx context.Context, artifactRef core.ArtifactRef, paths []string, definitionVersionEnd int64, definitionSnapshotEnd int64, definitionCommitEnd string, commitTimestampEnd int64) error
	// WriteEnrichment persists enrichment updates for code nodes.
	WriteEnrichment(ctx context.Context, updates []core.EnrichmentUpdate) error
	// LoadBlockEnrichmentInputs returns enrichment inputs for block IDs at the snapshot.
	LoadBlockEnrichmentInputs(ctx context.Context, artifactRef core.ArtifactRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error)
	// LoadPackageEnrichmentInputs returns enrichment inputs for package IDs at the snapshot.
	LoadPackageEnrichmentInputs(ctx context.Context, artifactRef core.ArtifactRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error)
	// LoadProjectEnrichmentInputs returns enrichment inputs for project IDs at the snapshot.
	LoadProjectEnrichmentInputs(ctx context.Context, artifactRef core.ArtifactRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error)
	// LookupEnrichmentSnapshots returns prior enrichment data for the IDs at the snapshot.
	LookupEnrichmentSnapshots(ctx context.Context, artifactRef core.ArtifactRef, ids []string, snapshot int64, nodeType core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error)
	// LoadArtifactMetadata loads activation metadata for the artifact_ref when present.
	LoadArtifactMetadata(ctx context.Context, artifactRef core.ArtifactRef) (core.ArtifactMetadata, bool, error)
	// UpsertArtifactMetadata writes activation metadata for the artifact_ref.
	UpsertArtifactMetadata(ctx context.Context, metadata core.ArtifactMetadata) error
	// LoadArtifactIndex loads the activation index for an artifact_id when present.
	LoadArtifactIndex(ctx context.Context, artifactID string) (core.ArtifactIndex, bool, error)
	// UpsertArtifactIndex writes the activation index for an artifact_id.
	UpsertArtifactIndex(ctx context.Context, index core.ArtifactIndex) error
	// DeleteArtifactIndex removes the activation index for an artifact_id.
	DeleteArtifactIndex(ctx context.Context, artifactID string) error
	// ClearRunID clears run_id values for nodes in the artifact_ref/run_id scope.
	ClearRunID(ctx context.Context, artifactRef core.ArtifactRef, runID string) error
	// CopyBranch duplicates all code nodes and edges from source to target with new UIDs.
	CopyBranch(ctx context.Context, source core.ArtifactRef, target core.ArtifactRef) error
	// DeleteBranch removes all code nodes and activation metadata for the artifact_ref.
	DeleteBranch(ctx context.Context, artifactRef core.ArtifactRef) error
}

// LLMCallLedgerWriter persists durable provider-call records when the backing store supports them.
type LLMCallLedgerWriter interface {
	// UpsertLLMCallRecords writes or updates the provided LLM call records.
	UpsertLLMCallRecords(ctx context.Context, records []core.LLMCallRecord) error
}
