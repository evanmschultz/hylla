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
	ArtifactRef   core.ArtifactRef // ArtifactRef identifies the repo branch to activate.
	RunID         string           // RunID scopes the staged nodes to clear.
	VersionStart  int64            // VersionStart is the snapshot to activate.
	TargetCommit  string           // TargetCommit is the commit hash to record.
	DefaultBranch string           // DefaultBranch updates the repo index default branch when set.
	Now           time.Time        // Now overrides the activation timestamp.
}

// Activate updates repo metadata, writes repo index data, and clears run_id fields.
func (s *Service) Activate(ctx context.Context, req ActivateRequest) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	if req.ArtifactRef.ArtifactID == "" {
		return fmt.Errorf("artifact_ref artifact_id is empty")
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

	pending, err := s.ledger.ListTasks(ctx, req.ArtifactRef, req.VersionStart, []core.IngestTaskStatus{
		core.IngestTaskPending,
		core.IngestTaskStructuralDone,
	})
	if err != nil {
		return fmt.Errorf("list pending tasks: %w", err)
	}
	if len(pending) > 0 {
		return fmt.Errorf("activation blocked: %d tasks not enriched", len(pending))
	}

	metadata, _, err := s.storage.LoadArtifactMetadata(ctx, req.ArtifactRef)
	if err != nil {
		return err
	}
	if metadata.ArtifactRef.ArtifactID == "" {
		metadata.ArtifactRef = req.ArtifactRef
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
	metadata = promoteSnapshotDescriptor(metadata, req.VersionStart, targetCommit)
	if err := s.storage.UpsertArtifactMetadata(ctx, metadata); err != nil {
		return err
	}

	index, _, err := s.storage.LoadArtifactIndex(ctx, req.ArtifactRef.ArtifactID)
	if err != nil {
		return err
	}
	index = copyIndexIdentity(index, metadata)
	index = upsertBranchIndex(index, req.ArtifactRef, req.VersionStart, targetCommit, now)
	if strings.TrimSpace(req.DefaultBranch) != "" {
		index.DefaultBranch = strings.TrimSpace(req.DefaultBranch)
	}
	if index.DefaultBranch == "" {
		index.DefaultBranch = req.ArtifactRef.Branch
	}
	if err := s.storage.UpsertArtifactIndex(ctx, index); err != nil {
		return err
	}

	if strings.TrimSpace(req.RunID) != "" {
		if err := s.storage.ClearRunID(ctx, req.ArtifactRef, req.RunID); err != nil {
			return err
		}
	}

	s.logger.Info("activation complete", "artifact_ref", req.ArtifactRef.String(), "snapshot", req.VersionStart)
	return nil
}

// CopyBranchRequest captures branch copy inputs.
type CopyBranchRequest struct {
	SourceRef          core.ArtifactRef // SourceRef identifies the source repo branch.
	TargetRef          core.ArtifactRef // TargetRef identifies the target repo branch.
	PreserveActivation bool             // PreserveActivation copies source activation metadata when the target commit exactly matches the source snapshot.
}

// CopyBranch duplicates a branch, including code nodes and metadata.
func (s *Service) CopyBranch(ctx context.Context, req CopyBranchRequest) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	if req.SourceRef.ArtifactID == "" || req.TargetRef.ArtifactID == "" {
		return fmt.Errorf("artifact_id is empty")
	}
	if req.SourceRef.ArtifactID != req.TargetRef.ArtifactID {
		return fmt.Errorf("source and target artifact_id must match")
	}
	if req.SourceRef.String() == req.TargetRef.String() {
		return fmt.Errorf("source and target artifact_ref are identical")
	}
	_, exists, err := s.storage.LoadArtifactMetadata(ctx, req.TargetRef)
	if err != nil {
		return err
	}
	if exists {
		return fmt.Errorf("target artifact_ref already exists")
	}
	if err := s.storage.CopyBranch(ctx, req.SourceRef, req.TargetRef); err != nil {
		return err
	}
	sourceMeta, _, err := s.storage.LoadArtifactMetadata(ctx, req.SourceRef)
	if err != nil {
		return err
	}
	now := time.Now().UTC()
	if sourceMeta.ArtifactRef.ArtifactID == "" {
		sourceMeta.ArtifactRef = req.SourceRef
	}
	metadata := copiedBranchMetadata(sourceMeta, req.TargetRef, req.PreserveActivation, now)
	if err := s.storage.UpsertArtifactMetadata(ctx, metadata); err != nil {
		return err
	}
	index, _, err := s.storage.LoadArtifactIndex(ctx, req.TargetRef.ArtifactID)
	if err != nil {
		return err
	}
	index = copyIndexIdentity(index, metadata)
	index = upsertBranchIndex(index, req.TargetRef, metadata.CurrentSnapshot, metadata.LastProcessedCommit, now)
	if index.DefaultBranch == "" {
		index.DefaultBranch = req.TargetRef.Branch
	}
	if err := s.storage.UpsertArtifactIndex(ctx, index); err != nil {
		return err
	}
	s.logger.Info("branch copied", "source", req.SourceRef.String(), "target", req.TargetRef.String())
	return nil
}

// copiedBranchMetadata builds target branch metadata for one branch copy operation.
func copiedBranchMetadata(sourceMeta core.ArtifactMetadata, targetRef core.ArtifactRef, preserveActivation bool, now time.Time) core.ArtifactMetadata {
	metadata := sourceMeta
	metadata.ArtifactRef = targetRef
	metadata.ProcessedAt = now
	if preserveActivation {
		return metadata
	}
	metadata.CurrentSnapshot = 0
	metadata.SnapshotLedger = nil
	metadata.IngestSnapshot = 0
	metadata.IngestSnapshotLedger = nil
	metadata.SnapshotDescriptors = nil
	metadata.LastProcessedCommit = ""
	metadata.TargetCommit = ""
	metadata.LastProcessedTag = ""
	metadata.LastStructuralCommit = ""
	metadata.LastEmbeddingCommit = ""
	metadata.LastEnrichmentCommit = ""
	metadata.LatestTag = ""
	metadata.LatestRelease = ""
	metadata.ModuleVersion = ""
	metadata.GitDescribe = ""
	return metadata
}

// copyIndexIdentity copies source/artifact taxonomy from metadata into an index record.
func copyIndexIdentity(index core.ArtifactIndex, metadata core.ArtifactMetadata) core.ArtifactIndex {
	if strings.TrimSpace(metadata.SourceID) != "" {
		index.SourceID = strings.TrimSpace(metadata.SourceID)
	}
	if metadata.SourceKind != "" {
		index.SourceKind = metadata.SourceKind
	}
	if strings.TrimSpace(metadata.SourceURL) != "" {
		index.SourceURL = strings.TrimSpace(metadata.SourceURL)
	}
	if metadata.ArtifactKind != "" {
		index.ArtifactKind = metadata.ArtifactKind
	}
	if strings.TrimSpace(metadata.ArtifactSubpath) != "" {
		index.ArtifactSubpath = strings.TrimSpace(metadata.ArtifactSubpath)
	}
	if metadata.Language != "" {
		index.Language = metadata.Language
	}
	return index
}

// DeleteBranch removes a branch and its activation metadata.
func (s *Service) DeleteBranch(ctx context.Context, repoRef core.ArtifactRef) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	if repoRef.ArtifactID == "" {
		return fmt.Errorf("artifact_ref artifact_id is empty")
	}
	if err := s.storage.DeleteBranch(ctx, repoRef); err != nil {
		return err
	}
	index, ok, err := s.storage.LoadArtifactIndex(ctx, repoRef.ArtifactID)
	if err != nil {
		return err
	}
	if !ok {
		return nil
	}
	remaining := make([]core.ArtifactIndexBranch, 0, len(index.Branches))
	for _, branch := range index.Branches {
		if branch.ArtifactRef.String() == repoRef.String() {
			continue
		}
		remaining = append(remaining, branch)
	}
	if len(remaining) == 0 {
		return s.storage.DeleteArtifactIndex(ctx, repoRef.ArtifactID)
	}
	index.Branches = remaining
	if index.DefaultBranch == repoRef.Branch {
		index.DefaultBranch = remaining[0].ArtifactRef.Branch
	}
	index.UpdatedAt = time.Now().UTC()
	return s.storage.UpsertArtifactIndex(ctx, index)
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

// promoteSnapshotDescriptor restores branch-facing descriptive metadata for the activated snapshot.
func promoteSnapshotDescriptor(metadata core.ArtifactMetadata, versionStart int64, targetCommit string) core.ArtifactMetadata {
	for _, descriptor := range metadata.SnapshotDescriptors {
		if descriptor.VersionInt != versionStart {
			continue
		}
		if strings.TrimSpace(targetCommit) != "" && strings.TrimSpace(descriptor.Commit) != "" && strings.TrimSpace(descriptor.Commit) != strings.TrimSpace(targetCommit) {
			continue
		}
		metadata.LatestTag = descriptor.LatestTag
		metadata.LatestRelease = descriptor.LatestRelease
		metadata.ModuleVersion = descriptor.ModuleVersion
		metadata.GitDescribe = descriptor.GitDescribe
		return metadata
	}
	return metadata
}

// upsertBranchIndex updates or inserts a branch entry in the repo index.
func upsertBranchIndex(index core.ArtifactIndex, ref core.ArtifactRef, snapshot int64, commit string, now time.Time) core.ArtifactIndex {
	index.ArtifactID = ref.ArtifactID
	index.UpdatedAt = now
	updated := false
	for i := range index.Branches {
		if index.Branches[i].ArtifactRef.String() == ref.String() {
			index.Branches[i].CurrentSnapshot = snapshot
			index.Branches[i].LastProcessedCommit = commit
			index.Branches[i].TargetCommit = commit
			index.Branches[i].UpdatedAt = now
			updated = true
			break
		}
	}
	if !updated {
		index.Branches = append(index.Branches, core.ArtifactIndexBranch{
			ArtifactRef:         ref,
			CurrentSnapshot:     snapshot,
			LastProcessedCommit: commit,
			TargetCommit:        commit,
			UpdatedAt:           now,
		})
	}
	return index
}
