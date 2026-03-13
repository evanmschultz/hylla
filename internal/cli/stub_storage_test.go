// Package cli provides test-only storage stubs.
package cli

import (
	"context"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// stubRepoMetadataRecord captures one repo metadata lookup result for tests.
type stubRepoMetadataRecord struct {
	metadata core.RepoMetadata // metadata is the returned metadata payload.
	ok       bool              // ok reports whether metadata exists for this repo_ref.
	err      error             // err returns a lookup failure when set.
}

// stubRepoIndexRecord captures one repo index lookup result for tests.
type stubRepoIndexRecord struct {
	index core.RepoIndex // index is the returned repo index payload.
	ok    bool           // ok reports whether index exists for this repo id.
	err   error          // err returns a lookup failure when set.
}

// copyBranchCall captures one CopyBranch invocation for tests.
type copyBranchCall struct {
	sourceRef core.RepoRef // sourceRef identifies the source branch.
	targetRef core.RepoRef // targetRef identifies the target branch.
}

// stubStorage implements ports.StoragePort for MCP handler tests.
type stubStorage struct {
	// queryResponse is the default response for Query calls.
	queryResponse []byte
	// queryResponses returns sequential responses when set.
	queryResponses [][]byte
	// queryResponseIndex tracks which sequential response is next.
	queryResponseIndex    int
	queryErr              error
	lastQuery             string
	lastVars              map[string]string
	installErr            error
	loadRepoMetadata      core.RepoMetadata
	loadRepoMetadataOK    bool
	loadRepoMetadataErr   error
	loadRepoMetadataCalls int
	loadRepoMetadataByRef map[string]stubRepoMetadataRecord
	loadRepoIndex         core.RepoIndex
	loadRepoIndexOK       bool
	loadRepoIndexErr      error
	loadRepoIndexByRepoID map[string]stubRepoIndexRecord
	upsertRepoMetadata    core.RepoMetadata
	upsertRepoMetadataErr error
	previousSnapshot      int64
	previousSnapshotErr   error
	// ledgerTasks holds tasks returned by ListTasks.
	ledgerTasks []core.IngestTask
	// ledgerListErr overrides ListTasks errors.
	ledgerListErr error
	// ledgerGetTask stores the task returned by GetTask.
	ledgerGetTask core.IngestTask
	// ledgerGetTaskOK reports whether GetTask should return a result.
	ledgerGetTaskOK bool
	// ledgerGetTaskErr overrides GetTask errors.
	ledgerGetTaskErr error
	// ledgerLatestTask stores the task returned by LatestTask.
	ledgerLatestTask core.IngestTask
	// ledgerLatestTaskOK reports whether LatestTask should return a result.
	ledgerLatestTaskOK bool
	// ledgerLatestTaskErr overrides LatestTask errors.
	ledgerLatestTaskErr error
	// copyBranchCalls records CopyBranch invocations.
	copyBranchCalls []copyBranchCall
	// copyBranchErr overrides CopyBranch failures.
	copyBranchErr error
	// deleteBranchCalls records DeleteBranch invocations.
	deleteBranchCalls []core.RepoRef
	// deleteBranchErr overrides DeleteBranch failures.
	deleteBranchErr error
	// deleteBranchPreserveIndex keeps repo index entries intact after DeleteBranch for targeted regressions.
	deleteBranchPreserveIndex bool
	// deleteRepoIndexCalls records DeleteRepoIndex invocations.
	deleteRepoIndexCalls []string
	// deleteRepoIndexErr overrides DeleteRepoIndex failures.
	deleteRepoIndexErr error
	// clearRunIDCalls records ClearRunID invocations.
	clearRunIDCalls int
}

// Ensure stubStorage satisfies StoragePort.
var (
	_ ports.StoragePort = (*stubStorage)(nil)
	// Ensure stubStorage satisfies LedgerPort.
	_ ports.LedgerPort = (*stubStorage)(nil)
)

// InstallSchema records the request and returns the configured error.
func (s *stubStorage) InstallSchema(_ context.Context) error {
	return s.installErr
}

// Query records the query and returns the configured response.
func (s *stubStorage) Query(_ context.Context, query string, vars map[string]string) ([]byte, error) {
	s.lastQuery = query
	s.lastVars = vars
	if s.queryErr != nil {
		return nil, s.queryErr
	}
	if len(s.queryResponses) > 0 {
		if s.queryResponseIndex < len(s.queryResponses) {
			response := s.queryResponses[s.queryResponseIndex]
			s.queryResponseIndex++
			if response == nil {
				return []byte(`{}`), nil
			}
			return response, nil
		}
		return []byte(`{}`), nil
	}
	if s.queryResponse == nil {
		return []byte(`{}`), nil
	}
	return s.queryResponse, nil
}

// WriteStructural is a no-op for tests.
func (s *stubStorage) WriteStructural(_ context.Context, _ core.StructuralBatch) error {
	return nil
}

// LookupProjects returns an empty result for tests.
func (s *stubStorage) LookupProjects(_ context.Context, _ core.RepoRef, _ []string) (map[string]core.NodeMetadata, error) {
	return map[string]core.NodeMetadata{}, nil
}

// LookupProjectsIntroduced returns an empty result for tests.
func (s *stubStorage) LookupProjectsIntroduced(_ context.Context, _ core.RepoRef, _ []string) (map[string]core.NodeMetadata, error) {
	return map[string]core.NodeMetadata{}, nil
}

// PreviousSnapshot returns zero for tests.
func (s *stubStorage) PreviousSnapshot(_ context.Context, _ core.RepoRef, _ int64) (int64, error) {
	if s.previousSnapshotErr != nil {
		return 0, s.previousSnapshotErr
	}
	return s.previousSnapshot, nil
}

// LookupPackages returns an empty result for tests.
func (s *stubStorage) LookupPackages(_ context.Context, _ core.RepoRef, _ []string) (map[string]core.NodeMetadata, error) {
	return map[string]core.NodeMetadata{}, nil
}

// LookupPackagesIntroduced returns an empty result for tests.
func (s *stubStorage) LookupPackagesIntroduced(_ context.Context, _ core.RepoRef, _ []string) (map[string]core.NodeMetadata, error) {
	return map[string]core.NodeMetadata{}, nil
}

// PackageIDsForFilePaths returns an empty result for tests.
func (s *stubStorage) PackageIDsForFilePaths(_ context.Context, _ core.RepoRef, _ []string) ([]string, error) {
	return nil, nil
}

// EmptyPackageIDs returns an empty result for tests.
func (s *stubStorage) EmptyPackageIDs(_ context.Context, _ core.RepoRef, _ []string) ([]string, error) {
	return nil, nil
}

// ProjectIDsForPackageIDs returns an empty result for tests.
func (s *stubStorage) ProjectIDsForPackageIDs(_ context.Context, _ core.RepoRef, _ []string) ([]string, error) {
	return nil, nil
}

// EmptyProjectIDs returns an empty result for tests.
func (s *stubStorage) EmptyProjectIDs(_ context.Context, _ core.RepoRef, _ []string) ([]string, error) {
	return nil, nil
}

// LookupBlocks returns an empty result for tests.
func (s *stubStorage) LookupBlocks(_ context.Context, _ core.RepoRef, _ []string) (map[string]core.NodeMetadata, error) {
	return map[string]core.NodeMetadata{}, nil
}

// LookupBlocksIntroduced returns an empty result for tests.
func (s *stubStorage) LookupBlocksIntroduced(_ context.Context, _ core.RepoRef, _ []string) (map[string]core.NodeMetadata, error) {
	return map[string]core.NodeMetadata{}, nil
}

// CloseProjects is a no-op for tests.
func (s *stubStorage) CloseProjects(_ context.Context, _ core.RepoRef, _ []string, _ int64, _ int64) error {
	return nil
}

// CloseProjectsDefinition is a no-op for tests.
func (s *stubStorage) CloseProjectsDefinition(_ context.Context, _ core.RepoRef, _ []string, _ int64, _ string, _ int64) error {
	return nil
}

// ClosePackages is a no-op for tests.
func (s *stubStorage) ClosePackages(_ context.Context, _ core.RepoRef, _ []string, _ int64, _ int64) error {
	return nil
}

// ClosePackagesDefinition is a no-op for tests.
func (s *stubStorage) ClosePackagesDefinition(_ context.Context, _ core.RepoRef, _ []string, _ int64, _ string, _ int64) error {
	return nil
}

// CloseBlocks is a no-op for tests.
func (s *stubStorage) CloseBlocks(_ context.Context, _ core.RepoRef, _ []string, _ int64, _ int64) error {
	return nil
}

// CloseBlocksDefinition is a no-op for tests.
func (s *stubStorage) CloseBlocksDefinition(_ context.Context, _ core.RepoRef, _ []string, _ int64, _ string, _ int64) error {
	return nil
}

// DeleteRun is a no-op for tests.
func (s *stubStorage) DeleteRun(_ context.Context, _ core.RepoRef, _ string) error {
	return nil
}

// CloseFilePaths is a no-op for tests.
func (s *stubStorage) CloseFilePaths(_ context.Context, _ core.RepoRef, _ []string, _ int64) error {
	return nil
}

// CloseFilePathsDefinition is a no-op for tests.
func (s *stubStorage) CloseFilePathsDefinition(_ context.Context, _ core.RepoRef, _ []string, _ int64, _ string) error {
	return nil
}

// WriteEnrichment is a no-op for tests.
func (s *stubStorage) WriteEnrichment(_ context.Context, _ []core.EnrichmentUpdate) error {
	return nil
}

// LoadBlockEnrichmentInputs returns an empty result for tests.
func (s *stubStorage) LoadBlockEnrichmentInputs(_ context.Context, _ core.RepoRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return map[string]core.EnrichmentInput{}, nil
}

// LoadPackageEnrichmentInputs returns an empty result for tests.
func (s *stubStorage) LoadPackageEnrichmentInputs(_ context.Context, _ core.RepoRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return map[string]core.EnrichmentInput{}, nil
}

// LoadProjectEnrichmentInputs returns an empty result for tests.
func (s *stubStorage) LoadProjectEnrichmentInputs(_ context.Context, _ core.RepoRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return map[string]core.EnrichmentInput{}, nil
}

// LookupEnrichmentSnapshots returns an empty result for tests.
func (s *stubStorage) LookupEnrichmentSnapshots(_ context.Context, _ core.RepoRef, _ []string, _ int64, _ core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error) {
	return map[string]core.EnrichmentSnapshot{}, nil
}

// LoadRepoMetadata returns configured metadata for tests.
func (s *stubStorage) LoadRepoMetadata(_ context.Context, ref core.RepoRef) (core.RepoMetadata, bool, error) {
	s.loadRepoMetadataCalls++
	if len(s.loadRepoMetadataByRef) > 0 {
		record, ok := s.loadRepoMetadataByRef[ref.String()]
		if !ok {
			return core.RepoMetadata{}, false, nil
		}
		if record.err != nil {
			return core.RepoMetadata{}, false, record.err
		}
		return record.metadata, record.ok, nil
	}
	if s.loadRepoMetadataErr != nil {
		return core.RepoMetadata{}, false, s.loadRepoMetadataErr
	}
	return s.loadRepoMetadata, s.loadRepoMetadataOK, nil
}

// UpsertRepoMetadata records the metadata for tests.
func (s *stubStorage) UpsertRepoMetadata(_ context.Context, metadata core.RepoMetadata) error {
	s.upsertRepoMetadata = metadata
	if len(s.loadRepoMetadataByRef) > 0 && metadata.RepoRef.RepoID != "" {
		s.loadRepoMetadataByRef[metadata.RepoRef.String()] = stubRepoMetadataRecord{
			metadata: metadata,
			ok:       true,
		}
	}
	return s.upsertRepoMetadataErr
}

// LoadRepoIndex returns an empty result for tests.
func (s *stubStorage) LoadRepoIndex(_ context.Context, repoID string) (core.RepoIndex, bool, error) {
	if len(s.loadRepoIndexByRepoID) > 0 {
		record, ok := s.loadRepoIndexByRepoID[repoID]
		if !ok {
			return core.RepoIndex{}, false, nil
		}
		if record.err != nil {
			return core.RepoIndex{}, false, record.err
		}
		return record.index, record.ok, nil
	}
	if s.loadRepoIndexErr != nil {
		return core.RepoIndex{}, false, s.loadRepoIndexErr
	}
	return s.loadRepoIndex, s.loadRepoIndexOK, nil
}

// UpsertRepoIndex is a no-op for tests.
func (s *stubStorage) UpsertRepoIndex(_ context.Context, index core.RepoIndex) error {
	if len(s.loadRepoIndexByRepoID) > 0 && strings.TrimSpace(index.RepoID) != "" {
		s.loadRepoIndexByRepoID[strings.TrimSpace(index.RepoID)] = stubRepoIndexRecord{
			index: index,
			ok:    true,
		}
	}
	return nil
}

// DeleteRepoIndex records repo index deletion for tests.
func (s *stubStorage) DeleteRepoIndex(_ context.Context, repoID string) error {
	s.deleteRepoIndexCalls = append(s.deleteRepoIndexCalls, repoID)
	return s.deleteRepoIndexErr
}

// ClearRunID is a no-op for tests.
func (s *stubStorage) ClearRunID(_ context.Context, _ core.RepoRef, _ string) error {
	s.clearRunIDCalls++
	return nil
}

// CopyBranch is a no-op for tests.
func (s *stubStorage) CopyBranch(_ context.Context, sourceRef core.RepoRef, targetRef core.RepoRef) error {
	s.copyBranchCalls = append(s.copyBranchCalls, copyBranchCall{
		sourceRef: sourceRef,
		targetRef: targetRef,
	})
	return s.copyBranchErr
}

// DeleteBranch records branch deletion for tests.
func (s *stubStorage) DeleteBranch(_ context.Context, repoRef core.RepoRef) error {
	s.deleteBranchCalls = append(s.deleteBranchCalls, repoRef)
	if !s.deleteBranchPreserveIndex && len(s.loadRepoIndexByRepoID) > 0 {
		repoID := strings.TrimSpace(repoRef.RepoID)
		record, ok := s.loadRepoIndexByRepoID[repoID]
		if ok {
			branches := make([]core.RepoIndexBranch, 0, len(record.index.Branches))
			targetBranch := strings.TrimSpace(repoRef.Branch)
			for _, branch := range record.index.Branches {
				if strings.TrimSpace(branch.RepoRef.Branch) == targetBranch {
					continue
				}
				branches = append(branches, branch)
			}
			record.index.Branches = branches
			s.loadRepoIndexByRepoID[repoID] = record
		}
	}
	return s.deleteBranchErr
}

// CreateTasks records tasks for ledger tests.
func (s *stubStorage) CreateTasks(_ context.Context, tasks []core.IngestTask) error {
	if len(tasks) == 0 {
		return nil
	}
	s.ledgerTasks = append(s.ledgerTasks, tasks...)
	return nil
}

// UpdateTask is a no-op for ledger tests.
func (s *stubStorage) UpdateTask(_ context.Context, _ core.IngestTaskUpdate) error {
	return nil
}

// ListTasks returns configured ledger tasks for tests.
func (s *stubStorage) ListTasks(_ context.Context, _ core.RepoRef, _ int64, _ []core.IngestTaskStatus) ([]core.IngestTask, error) {
	if s.ledgerListErr != nil {
		return nil, s.ledgerListErr
	}
	if s.ledgerTasks == nil {
		return nil, nil
	}
	return append([]core.IngestTask(nil), s.ledgerTasks...), nil
}

// GetTask returns the configured ledger task for tests.
func (s *stubStorage) GetTask(_ context.Context, _ core.RepoRef, _ string, _ int64) (core.IngestTask, bool, error) {
	if s.ledgerGetTaskErr != nil {
		return core.IngestTask{}, false, s.ledgerGetTaskErr
	}
	return s.ledgerGetTask, s.ledgerGetTaskOK, nil
}

// LatestTask returns the configured latest ledger task for tests.
func (s *stubStorage) LatestTask(_ context.Context, _ core.RepoRef, _ string, _ int64) (core.IngestTask, bool, error) {
	if s.ledgerLatestTaskErr != nil {
		return core.IngestTask{}, false, s.ledgerLatestTaskErr
	}
	return s.ledgerLatestTask, s.ledgerLatestTaskOK, nil
}
