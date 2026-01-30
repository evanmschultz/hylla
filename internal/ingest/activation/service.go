// Package activation orchestrates post-enrichment activation tasks.
package activation

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Service coordinates activation, branch copy, and branch delete operations.
type Service struct {
	storage ports.StoragePort
	ledger  ports.LedgerPort
	logger  ports.Logger
}

// NewService constructs an activation service with required ports.
func NewService(storage ports.StoragePort, ledger ports.LedgerPort, logger ports.Logger) (*Service, error) {
	if storage == nil {
		return nil, fmt.Errorf("storage port is nil")
	}
	if ledger == nil {
		return nil, fmt.Errorf("ledger port is nil")
	}
	if logger == nil {
		return nil, fmt.Errorf("logger is nil")
	}
	return &Service{storage: storage, ledger: ledger, logger: logger}, nil
}

// ActivateRequest captures activation inputs for a single repo snapshot.
type ActivateRequest struct {
	RepoRef       core.RepoRef // RepoRef identifies the repo branch to activate.
	RunID         string       // RunID scopes the staged nodes to clear.
	VersionStart  int64        // VersionStart is the snapshot to activate.
	TargetCommit  string       // TargetCommit is the commit hash to record.
	DefaultBranch string       // DefaultBranch updates the repo index default branch when set.
	Now           time.Time    // Now overrides the activation timestamp.
}

// Activate updates repo metadata, writes repo index data, and clears run_id fields.
func (s *Service) Activate(ctx context.Context, req ActivateRequest) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	if req.RepoRef.RepoID == "" {
		return fmt.Errorf("repo_ref repo_id is empty")
	}
	if req.VersionStart <= 0 {
		return fmt.Errorf("version_start must be positive")
	}
	targetCommit := strings.TrimSpace(req.TargetCommit)
	if targetCommit == "" {
		return fmt.Errorf("target_commit is empty")
	}
	now := req.Now
	if now.IsZero() {
		now = time.Now().UTC()
	}

	pending, err := s.ledger.ListTasks(ctx, req.RepoRef, req.VersionStart, []core.IngestTaskStatus{
		core.IngestTaskPending,
		core.IngestTaskStructuralDone,
	})
	if err != nil {
		return fmt.Errorf("list pending tasks: %w", err)
	}
	if len(pending) > 0 {
		return fmt.Errorf("activation blocked: %d tasks not enriched", len(pending))
	}

	metadata, _, err := s.storage.LoadRepoMetadata(ctx, req.RepoRef)
	if err != nil {
		return err
	}
	if metadata.RepoRef.RepoID == "" {
		metadata.RepoRef = req.RepoRef
	}
	if metadata.CurrentSnapshot > req.VersionStart {
		return fmt.Errorf("activation snapshot %d is behind current %d", req.VersionStart, metadata.CurrentSnapshot)
	}
	metadata.CurrentSnapshot = req.VersionStart
	metadata.TargetCommit = targetCommit
	metadata.LastProcessedCommit = targetCommit
	metadata.ProcessedAt = now
	metadata.SnapshotLedger = upsertSnapshotEntry(metadata.SnapshotLedger, core.SnapshotEntry{
		VersionInt: req.VersionStart,
		Commit:     targetCommit,
		Timestamp:  now.Unix(),
	})
	if err := s.storage.UpsertRepoMetadata(ctx, metadata); err != nil {
		return err
	}

	index, _, err := s.storage.LoadRepoIndex(ctx, req.RepoRef.RepoID)
	if err != nil {
		return err
	}
	index = upsertBranchIndex(index, req.RepoRef, req.VersionStart, targetCommit, now)
	if strings.TrimSpace(req.DefaultBranch) != "" {
		index.DefaultBranch = strings.TrimSpace(req.DefaultBranch)
	}
	if index.DefaultBranch == "" {
		index.DefaultBranch = req.RepoRef.Branch
	}
	if err := s.storage.UpsertRepoIndex(ctx, index); err != nil {
		return err
	}

	if strings.TrimSpace(req.RunID) != "" {
		if err := s.storage.ClearRunID(ctx, req.RepoRef, req.RunID); err != nil {
			return err
		}
	}

	s.logger.Info("activation complete", "repo_ref", req.RepoRef.String(), "snapshot", req.VersionStart)
	return nil
}

// CopyBranchRequest captures branch copy inputs.
type CopyBranchRequest struct {
	SourceRef core.RepoRef // SourceRef identifies the source repo branch.
	TargetRef core.RepoRef // TargetRef identifies the target repo branch.
}

// CopyBranch duplicates a branch, including code nodes and metadata.
func (s *Service) CopyBranch(ctx context.Context, req CopyBranchRequest) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	if req.SourceRef.RepoID == "" || req.TargetRef.RepoID == "" {
		return fmt.Errorf("repo_id is empty")
	}
	if req.SourceRef.RepoID != req.TargetRef.RepoID {
		return fmt.Errorf("source and target repo_id must match")
	}
	if req.SourceRef.String() == req.TargetRef.String() {
		return fmt.Errorf("source and target repo_ref are identical")
	}
	_, exists, err := s.storage.LoadRepoMetadata(ctx, req.TargetRef)
	if err != nil {
		return err
	}
	if exists {
		return fmt.Errorf("target repo_ref already exists")
	}
	if err := s.storage.CopyBranch(ctx, req.SourceRef, req.TargetRef); err != nil {
		return err
	}
	sourceMeta, _, err := s.storage.LoadRepoMetadata(ctx, req.SourceRef)
	if err != nil {
		return err
	}
	now := time.Now().UTC()
	if sourceMeta.RepoRef.RepoID == "" {
		sourceMeta.RepoRef = req.SourceRef
	}
	metadata := sourceMeta
	metadata.RepoRef = req.TargetRef
	metadata.ProcessedAt = now
	if err := s.storage.UpsertRepoMetadata(ctx, metadata); err != nil {
		return err
	}
	index, _, err := s.storage.LoadRepoIndex(ctx, req.TargetRef.RepoID)
	if err != nil {
		return err
	}
	index = upsertBranchIndex(index, req.TargetRef, metadata.CurrentSnapshot, metadata.LastProcessedCommit, now)
	if index.DefaultBranch == "" {
		index.DefaultBranch = req.TargetRef.Branch
	}
	if err := s.storage.UpsertRepoIndex(ctx, index); err != nil {
		return err
	}
	s.logger.Info("branch copied", "source", req.SourceRef.String(), "target", req.TargetRef.String())
	return nil
}

// DeleteBranch removes a branch and its activation metadata.
func (s *Service) DeleteBranch(ctx context.Context, repoRef core.RepoRef) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	if repoRef.RepoID == "" {
		return fmt.Errorf("repo_ref repo_id is empty")
	}
	if err := s.storage.DeleteBranch(ctx, repoRef); err != nil {
		return err
	}
	index, ok, err := s.storage.LoadRepoIndex(ctx, repoRef.RepoID)
	if err != nil {
		return err
	}
	if !ok {
		return nil
	}
	remaining := make([]core.RepoIndexBranch, 0, len(index.Branches))
	for _, branch := range index.Branches {
		if branch.RepoRef.String() == repoRef.String() {
			continue
		}
		remaining = append(remaining, branch)
	}
	if len(remaining) == 0 {
		return s.storage.DeleteRepoIndex(ctx, repoRef.RepoID)
	}
	index.Branches = remaining
	if index.DefaultBranch == repoRef.Branch {
		index.DefaultBranch = remaining[0].RepoRef.Branch
	}
	index.UpdatedAt = time.Now().UTC()
	return s.storage.UpsertRepoIndex(ctx, index)
}

// upsertSnapshotEntry inserts or updates a snapshot entry in the ledger.
func upsertSnapshotEntry(entries []core.SnapshotEntry, entry core.SnapshotEntry) []core.SnapshotEntry {
	if entry.VersionInt == 0 {
		return entries
	}
	for i := range entries {
		if entries[i].VersionInt == entry.VersionInt {
			entries[i] = entry
			return entries
		}
	}
	return append(entries, entry)
}

// upsertBranchIndex updates or inserts a branch entry in the repo index.
func upsertBranchIndex(index core.RepoIndex, ref core.RepoRef, snapshot int64, commit string, now time.Time) core.RepoIndex {
	index.RepoID = ref.RepoID
	index.UpdatedAt = now
	updated := false
	for i := range index.Branches {
		if index.Branches[i].RepoRef.String() == ref.String() {
			index.Branches[i].CurrentSnapshot = snapshot
			index.Branches[i].LastProcessedCommit = commit
			index.Branches[i].TargetCommit = commit
			index.Branches[i].UpdatedAt = now
			updated = true
			break
		}
	}
	if !updated {
		index.Branches = append(index.Branches, core.RepoIndexBranch{
			RepoRef:             ref,
			CurrentSnapshot:     snapshot,
			LastProcessedCommit: commit,
			TargetCommit:        commit,
			UpdatedAt:           now,
		})
	}
	return index
}
