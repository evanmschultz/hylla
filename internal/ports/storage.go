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
	LookupProjects(ctx context.Context, repoRef core.RepoRef, ids []string) (map[string]core.NodeMetadata, error)
	// LookupProjectsIntroduced returns earliest introduced metadata for projects, including closed nodes.
	LookupProjectsIntroduced(ctx context.Context, repoRef core.RepoRef, ids []string) (map[string]core.NodeMetadata, error)
	// PreviousSnapshot resolves the prior ingested snapshot for the repo_ref.
	PreviousSnapshot(ctx context.Context, repoRef core.RepoRef, currentStart int64) (int64, error)
	// LookupPackages returns latest package metadata for the provided IDs.
	LookupPackages(ctx context.Context, repoRef core.RepoRef, ids []string) (map[string]core.NodeMetadata, error)
	// LookupPackagesIntroduced returns earliest introduced metadata for packages, including closed nodes.
	LookupPackagesIntroduced(ctx context.Context, repoRef core.RepoRef, ids []string) (map[string]core.NodeMetadata, error)
	// PackageIDsForFilePaths returns open package IDs containing blocks at the given file paths.
	PackageIDsForFilePaths(ctx context.Context, repoRef core.RepoRef, paths []string) ([]string, error)
	// EmptyPackageIDs returns the subset of package IDs with no open blocks remaining.
	EmptyPackageIDs(ctx context.Context, repoRef core.RepoRef, packageIDs []string) ([]string, error)
	// ProjectIDsForPackageIDs returns project IDs for the provided package IDs.
	ProjectIDsForPackageIDs(ctx context.Context, repoRef core.RepoRef, packageIDs []string) ([]string, error)
	// EmptyProjectIDs returns the subset of project IDs with no open packages remaining.
	EmptyProjectIDs(ctx context.Context, repoRef core.RepoRef, projectIDs []string) ([]string, error)
	// LookupBlocks returns latest block metadata for the provided IDs.
	LookupBlocks(ctx context.Context, repoRef core.RepoRef, ids []string) (map[string]core.NodeMetadata, error)
	// LookupBlocksIntroduced returns earliest introduced metadata for blocks, including closed nodes.
	LookupBlocksIntroduced(ctx context.Context, repoRef core.RepoRef, ids []string) (map[string]core.NodeMetadata, error)
	// CloseProjects closes open project nodes by ID at the specified version end before currentStart.
	CloseProjects(ctx context.Context, repoRef core.RepoRef, ids []string, versionEnd int64, currentStart int64) error
	// CloseProjectsDefinition closes project definitions by ID at the specified definition end before currentStart.
	CloseProjectsDefinition(ctx context.Context, repoRef core.RepoRef, ids []string, definitionVersionEnd int64, definitionCommitEnd string, currentStart int64) error
	// ClosePackages closes open package nodes by ID at the specified version end before currentStart.
	ClosePackages(ctx context.Context, repoRef core.RepoRef, ids []string, versionEnd int64, currentStart int64) error
	// ClosePackagesDefinition closes package definitions by ID at the specified definition end before currentStart.
	ClosePackagesDefinition(ctx context.Context, repoRef core.RepoRef, ids []string, definitionVersionEnd int64, definitionCommitEnd string, currentStart int64) error
	// CloseBlocks closes open block nodes by ID at the specified version end before currentStart.
	CloseBlocks(ctx context.Context, repoRef core.RepoRef, ids []string, versionEnd int64, currentStart int64) error
	// CloseBlocksDefinition closes block definitions by ID at the specified definition end before currentStart.
	CloseBlocksDefinition(ctx context.Context, repoRef core.RepoRef, ids []string, definitionVersionEnd int64, definitionCommitEnd string, currentStart int64) error
	// DeleteRun removes staged data for the given repo_ref and run id.
	DeleteRun(ctx context.Context, repoRef core.RepoRef, runID string) error
	// CloseFilePaths closes block nodes for the given repo_ref and file paths.
	CloseFilePaths(ctx context.Context, repoRef core.RepoRef, paths []string, versionEnd int64) error
	// CloseFilePathsDefinition closes definition metadata for block nodes at the given file paths.
	CloseFilePathsDefinition(ctx context.Context, repoRef core.RepoRef, paths []string, definitionVersionEnd int64, definitionCommitEnd string) error
	// WriteEnrichment persists enrichment updates for code nodes.
	WriteEnrichment(ctx context.Context, updates []core.EnrichmentUpdate) error
	// LoadBlockEnrichmentInputs returns enrichment inputs for block IDs at the snapshot.
	LoadBlockEnrichmentInputs(ctx context.Context, repoRef core.RepoRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error)
	// LoadPackageEnrichmentInputs returns enrichment inputs for package IDs at the snapshot.
	LoadPackageEnrichmentInputs(ctx context.Context, repoRef core.RepoRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error)
	// LoadProjectEnrichmentInputs returns enrichment inputs for project IDs at the snapshot.
	LoadProjectEnrichmentInputs(ctx context.Context, repoRef core.RepoRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error)
	// LookupEnrichmentSnapshots returns prior enrichment data for the IDs at the snapshot.
	LookupEnrichmentSnapshots(ctx context.Context, repoRef core.RepoRef, ids []string, snapshot int64, nodeType core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error)
	// LoadRepoMetadata loads activation metadata for the repo_ref when present.
	LoadRepoMetadata(ctx context.Context, repoRef core.RepoRef) (core.RepoMetadata, bool, error)
	// UpsertRepoMetadata writes activation metadata for the repo_ref.
	UpsertRepoMetadata(ctx context.Context, metadata core.RepoMetadata) error
	// LoadRepoIndex loads the repo index for a repo_id when present.
	LoadRepoIndex(ctx context.Context, repoID string) (core.RepoIndex, bool, error)
	// UpsertRepoIndex writes the repo index for a repo_id.
	UpsertRepoIndex(ctx context.Context, index core.RepoIndex) error
	// DeleteRepoIndex removes the repo index for a repo_id.
	DeleteRepoIndex(ctx context.Context, repoID string) error
	// ClearRunID clears run_id values for nodes in the repo_ref/run_id scope.
	ClearRunID(ctx context.Context, repoRef core.RepoRef, runID string) error
	// CopyBranch duplicates all code nodes and edges from source to target with new UIDs.
	CopyBranch(ctx context.Context, source core.RepoRef, target core.RepoRef) error
	// DeleteBranch removes all code nodes and activation metadata for the repo_ref.
	DeleteBranch(ctx context.Context, repoRef core.RepoRef) error
}
