// Package cli provides test-only storage stubs.
package cli

import (
	"context"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// stubRepoMetadataRecord captures one artifact metadata lookup result for tests.
type stubRepoMetadataRecord struct {
	metadata core.ArtifactMetadata // metadata is the returned metadata payload.
	ok       bool                  // ok reports whether metadata exists for this artifact_ref.
	err      error                 // err returns a lookup failure when set.
}

// stubRepoIndexRecord captures one repo index lookup result for tests.
type stubRepoIndexRecord struct {
	index core.ArtifactIndex // index is the returned repo index payload.
	ok    bool               // ok reports whether index exists for this repo id.
	err   error              // err returns a lookup failure when set.
}

// copyBranchCall captures one CopyBranch invocation for tests.
type copyBranchCall struct {
	sourceRef core.ArtifactRef // sourceRef identifies the source branch.
	targetRef core.ArtifactRef // targetRef identifies the target branch.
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
	queries               []string
	lastVars              map[string]string
	installErr            error
	loadRepoMetadata      core.ArtifactMetadata
	loadRepoMetadataOK    bool
	loadRepoMetadataErr   error
	loadRepoMetadataCalls int
	loadRepoMetadataByRef map[string]stubRepoMetadataRecord
	loadRepoIndex         core.ArtifactIndex
	loadRepoIndexOK       bool
	loadRepoIndexErr      error
	loadRepoIndexByRepoID map[string]stubRepoIndexRecord
	// writeStructuralBatch records the last structural batch written during a test.
	writeStructuralBatch core.StructuralBatch
	// writeStructuralErr overrides WriteStructural failures.
	writeStructuralErr error
	// loadOpenStructuralBatch returns the current open structural rows for structural materialization tests.
	loadOpenStructuralBatch core.StructuralBatch
	// writeEnrichmentUpdates records the last enrichment updates written during a test.
	writeEnrichmentUpdates []core.EnrichmentUpdate
	// writeEnrichmentErr overrides WriteEnrichment failures.
	writeEnrichmentErr    error
	upsertRepoMetadata    core.ArtifactMetadata
	upsertRepoMetadataErr error
	previousSnapshot      int64
	previousSnapshotErr   error
	// loadBlockEnrichmentInputs returns block enrichment inputs keyed by node ID.
	loadBlockEnrichmentInputs map[string]core.EnrichmentInput
	// loadPackageEnrichmentInputs returns package enrichment inputs keyed by node ID.
	loadPackageEnrichmentInputs map[string]core.EnrichmentInput
	// loadProjectEnrichmentInputs returns project enrichment inputs keyed by node ID.
	loadProjectEnrichmentInputs map[string]core.EnrichmentInput
	// lookupEnrichmentSnapshots returns prior enrichment snapshots keyed by node ID.
	lookupEnrichmentSnapshots map[string]core.EnrichmentSnapshot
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
	// ledgerTaskUpdates records task update mutations for tests.
	ledgerTaskUpdates []core.IngestTaskUpdate
	// copyBranchCalls records CopyBranch invocations.
	copyBranchCalls []copyBranchCall
	// copyBranchErr overrides CopyBranch failures.
	copyBranchErr error
	// deleteBranchCalls records DeleteBranch invocations.
	deleteBranchCalls []core.ArtifactRef
	// deleteBranchErr overrides DeleteBranch failures.
	deleteBranchErr error
	// deleteBranchPreserveIndex keeps repo index entries intact after DeleteBranch for targeted regressions.
	deleteBranchPreserveIndex bool
	// deleteRepoIndexCalls records DeleteArtifactIndex invocations.
	deleteRepoIndexCalls []string
	// deleteRepoIndexErr overrides DeleteArtifactIndex failures.
	deleteRepoIndexErr error
	// clearRunIDCalls records ClearRunID invocations.
	clearRunIDCalls int
	// upsertLLMCallRecords records durable LLM call writes for tests.
	upsertLLMCallRecords []core.LLMCallRecord
	// upsertLLMCallRecordsErr overrides durable LLM call write failures.
	upsertLLMCallRecordsErr error
	// touchOpenStructuralMetadataProjects reports the touched project-row count returned to callers.
	touchOpenStructuralMetadataProjects int
	// touchOpenStructuralMetadataPackages reports the touched package-row count returned to callers.
	touchOpenStructuralMetadataPackages int
	// touchOpenStructuralMetadataBlocks reports the touched block-row count returned to callers.
	touchOpenStructuralMetadataBlocks int
}

// Ensure stubStorage satisfies StoragePort.
var (
	_ ports.StoragePort = (*stubStorage)(nil)
	// Ensure stubStorage satisfies LedgerPort.
	_ ports.LedgerPort = (*stubStorage)(nil)
	// Ensure stubStorage satisfies optional LLM call persistence.
	_ ports.LLMCallLedgerWriter = (*stubStorage)(nil)
)

// InstallSchema records the request and returns the configured error.
func (s *stubStorage) InstallSchema(_ context.Context) error {
	return s.installErr
}

// Query records the query and returns the configured response.
func (s *stubStorage) Query(_ context.Context, query string, vars map[string]string) ([]byte, error) {
	s.lastQuery = query
	s.queries = append(s.queries, query)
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

// UpsertLLMCallRecords records durable LLM call writes for tests.
func (s *stubStorage) UpsertLLMCallRecords(_ context.Context, records []core.LLMCallRecord) error {
	s.upsertLLMCallRecords = append([]core.LLMCallRecord(nil), records...)
	return s.upsertLLMCallRecordsErr
}

// WriteStructural records the last structural batch for tests.
func (s *stubStorage) WriteStructural(_ context.Context, batch core.StructuralBatch) error {
	s.writeStructuralBatch = batch
	return s.writeStructuralErr
}

// LookupProjects returns an empty result for tests.
func (s *stubStorage) LookupProjects(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return map[string]core.NodeMetadata{}, nil
}

// LookupProjectsIntroduced returns an empty result for tests.
func (s *stubStorage) LookupProjectsIntroduced(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return map[string]core.NodeMetadata{}, nil
}

// PreviousSnapshot returns zero for tests.
func (s *stubStorage) PreviousSnapshot(_ context.Context, _ core.ArtifactRef, _ int64) (int64, error) {
	if s.previousSnapshotErr != nil {
		return 0, s.previousSnapshotErr
	}
	return s.previousSnapshot, nil
}

// LookupPackages returns an empty result for tests.
func (s *stubStorage) LookupPackages(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return map[string]core.NodeMetadata{}, nil
}

// LookupPackagesIntroduced returns an empty result for tests.
func (s *stubStorage) LookupPackagesIntroduced(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return map[string]core.NodeMetadata{}, nil
}

// PackageIDsForFilePaths returns an empty result for tests.
func (s *stubStorage) PackageIDsForFilePaths(_ context.Context, _ core.ArtifactRef, _ []string) ([]string, error) {
	return nil, nil
}

// EmptyPackageIDs returns an empty result for tests.
func (s *stubStorage) EmptyPackageIDs(_ context.Context, _ core.ArtifactRef, _ []string) ([]string, error) {
	return nil, nil
}

// ProjectIDsForPackageIDs returns an empty result for tests.
func (s *stubStorage) ProjectIDsForPackageIDs(_ context.Context, _ core.ArtifactRef, _ []string) ([]string, error) {
	return nil, nil
}

// EmptyProjectIDs returns an empty result for tests.
func (s *stubStorage) EmptyProjectIDs(_ context.Context, _ core.ArtifactRef, _ []string) ([]string, error) {
	return nil, nil
}

// LookupBlocks returns an empty result for tests.
func (s *stubStorage) LookupBlocks(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return map[string]core.NodeMetadata{}, nil
}

// LookupBlocksIntroduced returns an empty result for tests.
func (s *stubStorage) LookupBlocksIntroduced(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return map[string]core.NodeMetadata{}, nil
}

// LoadOpenStructuralBatch returns the configured open structural rows for tests.
func (s *stubStorage) LoadOpenStructuralBatch(_ context.Context, _ core.ArtifactRef, _ []string, _ []string, _ []string) (core.StructuralBatch, error) {
	return s.loadOpenStructuralBatch, nil
}

// TouchOpenStructuralMetadata returns configured touched-row counts for tests.
func (s *stubStorage) TouchOpenStructuralMetadata(_ context.Context, _ core.ArtifactRef, _ string, _ []string, _ []string, _ []string) (int, int, int, error) {
	return s.touchOpenStructuralMetadataProjects, s.touchOpenStructuralMetadataPackages, s.touchOpenStructuralMetadataBlocks, nil
}

// CloseProjects is a no-op for tests.
func (s *stubStorage) CloseProjects(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ int64, _ int64) error {
	return nil
}

// CloseProjectsDefinition is a no-op for tests.
func (s *stubStorage) CloseProjectsDefinition(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ string, _ int64, _ int64) error {
	return nil
}

// ClosePackages is a no-op for tests.
func (s *stubStorage) ClosePackages(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ int64, _ int64) error {
	return nil
}

// ClosePackagesDefinition is a no-op for tests.
func (s *stubStorage) ClosePackagesDefinition(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ string, _ int64, _ int64) error {
	return nil
}

// CloseBlocks is a no-op for tests.
func (s *stubStorage) CloseBlocks(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ int64, _ int64) error {
	return nil
}

// CloseBlocksDefinition is a no-op for tests.
func (s *stubStorage) CloseBlocksDefinition(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ string, _ int64, _ int64) error {
	return nil
}

// DeleteRun is a no-op for tests.
func (s *stubStorage) DeleteRun(_ context.Context, _ core.ArtifactRef, _ string) error {
	return nil
}

// CloseFilePaths is a no-op for tests.
func (s *stubStorage) CloseFilePaths(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ int64) error {
	return nil
}

// CloseFilePathsDefinition is a no-op for tests.
func (s *stubStorage) CloseFilePathsDefinition(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ string, _ int64) error {
	return nil
}

// WriteEnrichment records enrichment writes for tests.
func (s *stubStorage) WriteEnrichment(_ context.Context, updates []core.EnrichmentUpdate) error {
	s.writeEnrichmentUpdates = append([]core.EnrichmentUpdate(nil), updates...)
	return s.writeEnrichmentErr
}

// LoadBlockEnrichmentInputs returns configured block inputs for tests.
func (s *stubStorage) LoadBlockEnrichmentInputs(_ context.Context, _ core.ArtifactRef, ids []string, _ int64) (map[string]core.EnrichmentInput, error) {
	if len(s.loadBlockEnrichmentInputs) == 0 {
		return map[string]core.EnrichmentInput{}, nil
	}
	return filterEnrichmentInputs(s.loadBlockEnrichmentInputs, ids), nil
}

// LoadPackageEnrichmentInputs returns configured package inputs for tests.
func (s *stubStorage) LoadPackageEnrichmentInputs(_ context.Context, _ core.ArtifactRef, ids []string, _ int64) (map[string]core.EnrichmentInput, error) {
	if len(s.loadPackageEnrichmentInputs) == 0 {
		return map[string]core.EnrichmentInput{}, nil
	}
	return filterEnrichmentInputs(s.loadPackageEnrichmentInputs, ids), nil
}

// LoadProjectEnrichmentInputs returns configured project inputs for tests.
func (s *stubStorage) LoadProjectEnrichmentInputs(_ context.Context, _ core.ArtifactRef, ids []string, _ int64) (map[string]core.EnrichmentInput, error) {
	if len(s.loadProjectEnrichmentInputs) == 0 {
		return map[string]core.EnrichmentInput{}, nil
	}
	return filterEnrichmentInputs(s.loadProjectEnrichmentInputs, ids), nil
}

// LookupEnrichmentSnapshots returns configured prior enrichment snapshots for tests.
func (s *stubStorage) LookupEnrichmentSnapshots(_ context.Context, _ core.ArtifactRef, ids []string, _ int64, _ core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error) {
	if len(s.lookupEnrichmentSnapshots) == 0 {
		return map[string]core.EnrichmentSnapshot{}, nil
	}
	return filterEnrichmentSnapshots(s.lookupEnrichmentSnapshots, ids), nil
}

// LoadArtifactMetadata returns configured metadata for tests.
func (s *stubStorage) LoadArtifactMetadata(_ context.Context, ref core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
	s.loadRepoMetadataCalls++
	if len(s.loadRepoMetadataByRef) > 0 {
		record, ok := s.loadRepoMetadataByRef[ref.String()]
		if !ok {
			return core.ArtifactMetadata{}, false, nil
		}
		if record.err != nil {
			return core.ArtifactMetadata{}, false, record.err
		}
		return record.metadata, record.ok, nil
	}
	if s.loadRepoMetadataErr != nil {
		return core.ArtifactMetadata{}, false, s.loadRepoMetadataErr
	}
	return s.loadRepoMetadata, s.loadRepoMetadataOK, nil
}

// UpsertArtifactMetadata records the metadata for tests.
func (s *stubStorage) UpsertArtifactMetadata(_ context.Context, metadata core.ArtifactMetadata) error {
	s.upsertRepoMetadata = metadata
	if len(s.loadRepoMetadataByRef) > 0 && metadata.ArtifactRef.ArtifactID != "" {
		s.loadRepoMetadataByRef[metadata.ArtifactRef.String()] = stubRepoMetadataRecord{
			metadata: metadata,
			ok:       true,
		}
	} else {
		s.loadRepoMetadata = metadata
		s.loadRepoMetadataOK = true
	}
	return s.upsertRepoMetadataErr
}

// LoadArtifactIndex returns an empty result for tests.
func (s *stubStorage) LoadArtifactIndex(_ context.Context, repoID string) (core.ArtifactIndex, bool, error) {
	if len(s.loadRepoIndexByRepoID) > 0 {
		record, ok := s.loadRepoIndexByRepoID[repoID]
		if !ok {
			return core.ArtifactIndex{}, false, nil
		}
		if record.err != nil {
			return core.ArtifactIndex{}, false, record.err
		}
		return record.index, record.ok, nil
	}
	if s.loadRepoIndexErr != nil {
		return core.ArtifactIndex{}, false, s.loadRepoIndexErr
	}
	return s.loadRepoIndex, s.loadRepoIndexOK, nil
}

// UpsertArtifactIndex is a no-op for tests.
func (s *stubStorage) UpsertArtifactIndex(_ context.Context, index core.ArtifactIndex) error {
	if len(s.loadRepoIndexByRepoID) > 0 && strings.TrimSpace(index.ArtifactID) != "" {
		s.loadRepoIndexByRepoID[strings.TrimSpace(index.ArtifactID)] = stubRepoIndexRecord{
			index: index,
			ok:    true,
		}
	}
	return nil
}

// DeleteArtifactIndex records repo index deletion for tests.
func (s *stubStorage) DeleteArtifactIndex(_ context.Context, repoID string) error {
	s.deleteRepoIndexCalls = append(s.deleteRepoIndexCalls, repoID)
	return s.deleteRepoIndexErr
}

// ClearRunID is a no-op for tests.
func (s *stubStorage) ClearRunID(_ context.Context, _ core.ArtifactRef, _ string) error {
	s.clearRunIDCalls++
	return nil
}

// CopyBranch is a no-op for tests.
func (s *stubStorage) CopyBranch(_ context.Context, sourceRef core.ArtifactRef, targetRef core.ArtifactRef) error {
	s.copyBranchCalls = append(s.copyBranchCalls, copyBranchCall{
		sourceRef: sourceRef,
		targetRef: targetRef,
	})
	return s.copyBranchErr
}

// DeleteBranch records branch deletion for tests.
func (s *stubStorage) DeleteBranch(_ context.Context, repoRef core.ArtifactRef) error {
	s.deleteBranchCalls = append(s.deleteBranchCalls, repoRef)
	if !s.deleteBranchPreserveIndex && len(s.loadRepoIndexByRepoID) > 0 {
		repoID := strings.TrimSpace(repoRef.ArtifactID)
		record, ok := s.loadRepoIndexByRepoID[repoID]
		if ok {
			branches := make([]core.ArtifactIndexBranch, 0, len(record.index.Branches))
			targetBranch := strings.TrimSpace(repoRef.Branch)
			for _, branch := range record.index.Branches {
				if strings.TrimSpace(branch.ArtifactRef.Branch) == targetBranch {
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
func (s *stubStorage) UpdateTask(_ context.Context, update core.IngestTaskUpdate) error {
	s.ledgerTaskUpdates = append(s.ledgerTaskUpdates, update)
	return nil
}

// ListTasks returns configured ledger tasks for tests.
func (s *stubStorage) ListTasks(_ context.Context, _ core.ArtifactRef, _ int64, _ []core.IngestTaskStatus) ([]core.IngestTask, error) {
	if s.ledgerListErr != nil {
		return nil, s.ledgerListErr
	}
	if s.ledgerTasks == nil {
		return nil, nil
	}
	return append([]core.IngestTask(nil), s.ledgerTasks...), nil
}

// GetTask returns the configured ledger task for tests.
func (s *stubStorage) GetTask(_ context.Context, _ core.ArtifactRef, _ string, _ int64) (core.IngestTask, bool, error) {
	if s.ledgerGetTaskErr != nil {
		return core.IngestTask{}, false, s.ledgerGetTaskErr
	}
	return s.ledgerGetTask, s.ledgerGetTaskOK, nil
}

// LatestTask returns the configured latest ledger task for tests.
func (s *stubStorage) LatestTask(_ context.Context, _ core.ArtifactRef, _ string, _ int64) (core.IngestTask, bool, error) {
	if s.ledgerLatestTaskErr != nil {
		return core.IngestTask{}, false, s.ledgerLatestTaskErr
	}
	return s.ledgerLatestTask, s.ledgerLatestTaskOK, nil
}

// filterEnrichmentInputs selects configured enrichment inputs by ID while preserving map shape.
func filterEnrichmentInputs(all map[string]core.EnrichmentInput, ids []string) map[string]core.EnrichmentInput {
	filtered := make(map[string]core.EnrichmentInput, len(ids))
	for _, id := range ids {
		if input, ok := all[id]; ok {
			filtered[id] = input
		}
	}
	return filtered
}

// filterEnrichmentSnapshots selects configured enrichment snapshots by ID while preserving map shape.
func filterEnrichmentSnapshots(all map[string]core.EnrichmentSnapshot, ids []string) map[string]core.EnrichmentSnapshot {
	filtered := make(map[string]core.EnrichmentSnapshot, len(ids))
	for _, id := range ids {
		if snapshot, ok := all[id]; ok {
			filtered[id] = snapshot
		}
	}
	return filtered
}
