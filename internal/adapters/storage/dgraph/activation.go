// Package dgraph provides Dgraph-specific storage adapters.
package dgraph

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// LoadArtifactMetadata loads activation metadata for an artifact_ref when present.
func (s *Storage) LoadArtifactMetadata(ctx context.Context, artifactRef core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
	if s == nil {
		return core.ArtifactMetadata{}, false, fmt.Errorf("storage is nil")
	}
	if artifactRef.ArtifactID == "" {
		return core.ArtifactMetadata{}, false, fmt.Errorf("artifact_ref artifact_id is empty")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return core.ArtifactMetadata{}, false, err
	}
	filter := joinFilterClauses("type(artifact.Metadata)", artifactBranchFilter(artifactRef))
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) {
			source_id
			source_kind
			source_url
			artifact_id
			artifact_kind
			branch
			artifact_ref
			artifact_subpath
			update_policy
			language
			current_snapshot
			snapshot_ledger
			last_processed_commit
			target_commit
			last_processed_tag
			processed_at
			ingest_version
			schema_rev
			enrichment_models
			embedding_model
			enrichment_mode
			ingest_snapshot
			ingest_snapshot_ledger
			snapshot_descriptors
			repo_project_snapshots {
				id
				artifact_ref
				branch
				snapshot_start
				snapshot_end
				version_start
				version_end
				version_semver_str
				version_timestamp
				latest_commit
			}
			last_structural_commit
			last_embedding_commit
			last_enrichment_commit
			latest_tag
			latest_release
			module_version
			git_describe
			readme_markdown
			top_level_markdown_docs
			summary_available
			embedding_mode
			enrichment_status
			enrichment_error
			enrichment_started_at
			enrichment_ended_at
			llm_cost_summary
		}
	}`, artifactRefValue(artifactRef), filter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return core.ArtifactMetadata{}, false, fmt.Errorf("query repo metadata: %w", err)
	}
	var result struct {
		Q []struct {
			SourceID             string `json:"source_id"`
			SourceKind           string `json:"source_kind"`
			SourceURL            string `json:"source_url"`
			ArtifactID           string `json:"artifact_id"`
			ArtifactKind         string `json:"artifact_kind"`
			Branch               string `json:"branch"`
			ArtifactRef          string `json:"artifact_ref"`
			ArtifactSubpath      string `json:"artifact_subpath"`
			UpdatePolicy         string `json:"update_policy"`
			Language             string `json:"language"`
			CurrentSnapshot      int64  `json:"current_snapshot"`
			SnapshotLedger       string `json:"snapshot_ledger"`
			LastProcessedCommit  string `json:"last_processed_commit"`
			TargetCommit         string `json:"target_commit"`
			LastProcessedTag     string `json:"last_processed_tag"`
			ProcessedAt          string `json:"processed_at"`
			IngestVersion        string `json:"ingest_version"`
			SchemaRev            string `json:"schema_rev"`
			IngestSnapshot       int64  `json:"ingest_snapshot"`
			IngestSnapshotLedger string `json:"ingest_snapshot_ledger"`
			SnapshotDescriptors  string `json:"snapshot_descriptors"`
			RepoProjectSnapshots []struct {
				ID               string `json:"id"`
				ArtifactRef      string `json:"artifact_ref"`
				Branch           string `json:"branch"`
				SnapshotStart    int64  `json:"snapshot_start"`
				SnapshotEnd      int64  `json:"snapshot_end"`
				VersionStart     int64  `json:"version_start"`
				VersionEnd       int64  `json:"version_end"`
				VersionSemverStr string `json:"version_semver_str"`
				VersionTimestamp int64  `json:"version_timestamp"`
				LatestCommit     string `json:"latest_commit"`
			} `json:"repo_project_snapshots"`
			LastStructuralCommit string `json:"last_structural_commit"`
			LastEmbeddingCommit  string `json:"last_embedding_commit"`
			LastEnrichmentCommit string `json:"last_enrichment_commit"`
			LatestTag            string `json:"latest_tag"`
			LatestRelease        string `json:"latest_release"`
			ModuleVersion        string `json:"module_version"`
			GitDescribe          string `json:"git_describe"`
			ReadmeMarkdown       string `json:"readme_markdown"`
			TopLevelMarkdownDocs string `json:"top_level_markdown_docs"`
			EnrichmentModels     string `json:"enrichment_models"`
			EmbeddingModel       string `json:"embedding_model"`
			EnrichmentMode       string `json:"enrichment_mode"`
			SummaryAvailable     bool   `json:"summary_available"`
			EmbeddingMode        string `json:"embedding_mode"`
			EnrichmentStatus     string `json:"enrichment_status"`
			EnrichmentError      string `json:"enrichment_error"`
			EnrichmentStartedAt  string `json:"enrichment_started_at"`
			EnrichmentEndedAt    string `json:"enrichment_ended_at"`
			LLMCostSummary       string `json:"llm_cost_summary"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return core.ArtifactMetadata{}, false, fmt.Errorf("decode repo metadata: %w", err)
	}
	if len(result.Q) == 0 {
		return core.ArtifactMetadata{}, false, nil
	}
	node := result.Q[0]
	ledger := make([]core.SnapshotEntry, 0)
	if strings.TrimSpace(node.SnapshotLedger) != "" {
		if err := json.Unmarshal([]byte(node.SnapshotLedger), &ledger); err != nil {
			return core.ArtifactMetadata{}, false, fmt.Errorf("decode snapshot ledger: %w", err)
		}
	}
	ingestLedger := make([]core.SnapshotEntry, 0)
	if strings.TrimSpace(node.IngestSnapshotLedger) != "" {
		if err := json.Unmarshal([]byte(node.IngestSnapshotLedger), &ingestLedger); err != nil {
			return core.ArtifactMetadata{}, false, fmt.Errorf("decode ingest snapshot ledger: %w", err)
		}
	}
	snapshotDescriptors := make([]core.SnapshotDescriptorEntry, 0)
	if strings.TrimSpace(node.SnapshotDescriptors) != "" {
		if err := json.Unmarshal([]byte(node.SnapshotDescriptors), &snapshotDescriptors); err != nil {
			return core.ArtifactMetadata{}, false, fmt.Errorf("decode snapshot descriptors: %w", err)
		}
	}
	processedAt := time.Time{}
	if strings.TrimSpace(node.ProcessedAt) != "" {
		if parsed, err := time.Parse(time.RFC3339Nano, node.ProcessedAt); err == nil {
			processedAt = parsed
		}
	}
	var updatePolicy *core.ArtifactUpdatePolicy
	if strings.TrimSpace(node.UpdatePolicy) != "" {
		updatePolicy = &core.ArtifactUpdatePolicy{}
		if err := json.Unmarshal([]byte(node.UpdatePolicy), updatePolicy); err != nil {
			return core.ArtifactMetadata{}, false, fmt.Errorf("decode update policy: %w", err)
		}
	}
	enrichmentStartedAt := time.Time{}
	if strings.TrimSpace(node.EnrichmentStartedAt) != "" {
		if parsed, err := time.Parse(time.RFC3339Nano, node.EnrichmentStartedAt); err == nil {
			enrichmentStartedAt = parsed
		}
	}
	enrichmentEndedAt := time.Time{}
	if strings.TrimSpace(node.EnrichmentEndedAt) != "" {
		if parsed, err := time.Parse(time.RFC3339Nano, node.EnrichmentEndedAt); err == nil {
			enrichmentEndedAt = parsed
		}
	}
	projectSnapshots := make([]core.RepoProjectSnapshot, 0, len(node.RepoProjectSnapshots))
	for _, snapshot := range node.RepoProjectSnapshots {
		projectSnapshots = append(projectSnapshots, core.RepoProjectSnapshot{
			ID:               snapshot.ID,
			ArtifactRef:      snapshot.ArtifactRef,
			Branch:           snapshot.Branch,
			SnapshotStart:    snapshot.SnapshotStart,
			SnapshotEnd:      snapshot.SnapshotEnd,
			VersionStart:     snapshot.VersionStart,
			VersionEnd:       snapshot.VersionEnd,
			VersionSemverStr: snapshot.VersionSemverStr,
			VersionTimestamp: snapshot.VersionTimestamp,
			LatestCommit:     snapshot.LatestCommit,
		})
	}
	return core.ArtifactMetadata{
		SourceID:             node.SourceID,
		SourceKind:           core.SourceKind(node.SourceKind),
		SourceURL:            node.SourceURL,
		ArtifactRef:          core.ArtifactRef{ArtifactID: node.ArtifactID, Branch: node.Branch},
		ArtifactKind:         core.ArtifactKind(node.ArtifactKind),
		Language:             core.Language(node.Language),
		ArtifactSubpath:      node.ArtifactSubpath,
		UpdatePolicy:         updatePolicy,
		CurrentSnapshot:      node.CurrentSnapshot,
		SnapshotLedger:       ledger,
		LastProcessedCommit:  node.LastProcessedCommit,
		TargetCommit:         node.TargetCommit,
		LastProcessedTag:     node.LastProcessedTag,
		ProcessedAt:          processedAt,
		IngestVersion:        node.IngestVersion,
		SchemaRev:            node.SchemaRev,
		IngestSnapshot:       node.IngestSnapshot,
		IngestSnapshotLedger: ingestLedger,
		SnapshotDescriptors:  snapshotDescriptors,
		RepoProjectSnapshots: projectSnapshots,
		LastStructuralCommit: node.LastStructuralCommit,
		LastEmbeddingCommit:  node.LastEmbeddingCommit,
		LastEnrichmentCommit: node.LastEnrichmentCommit,
		LatestTag:            node.LatestTag,
		LatestRelease:        node.LatestRelease,
		ModuleVersion:        node.ModuleVersion,
		GitDescribe:          node.GitDescribe,
		ReadmeMarkdown:       node.ReadmeMarkdown,
		TopLevelMarkdownDocs: node.TopLevelMarkdownDocs,
		EnrichmentModels:     node.EnrichmentModels,
		EmbeddingModel:       node.EmbeddingModel,
		EnrichmentMode:       node.EnrichmentMode,
		SummaryAvailable:     node.SummaryAvailable,
		EmbeddingMode:        node.EmbeddingMode,
		EnrichmentStatus:     core.EnrichmentStatus(node.EnrichmentStatus),
		EnrichmentError:      node.EnrichmentError,
		EnrichmentStartedAt:  enrichmentStartedAt,
		EnrichmentEndedAt:    enrichmentEndedAt,
		LLMCostSummary:       node.LLMCostSummary,
	}, true, nil
}

// UpsertArtifactMetadata writes activation metadata for an artifact_ref.
func (s *Storage) UpsertArtifactMetadata(ctx context.Context, metadata core.ArtifactMetadata) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	if metadata.ArtifactRef.ArtifactID == "" {
		return fmt.Errorf("artifact_ref artifact_id is empty")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	filter := joinFilterClauses("type(artifact.Metadata)", artifactBranchFilter(metadata.ArtifactRef))
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) { uid }
	}`, artifactRefValue(metadata.ArtifactRef), filter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return fmt.Errorf("query repo metadata: %w", err)
	}
	var result struct {
		Q []struct {
			UID string `json:"uid"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return fmt.Errorf("decode repo metadata: %w", err)
	}
	subject := "_:meta"
	if len(result.Q) > 0 && result.Q[0].UID != "" {
		subject = "<" + result.Q[0].UID + ">"
	}
	ledgerRaw, err := json.Marshal(metadata.SnapshotLedger)
	if err != nil {
		return fmt.Errorf("marshal snapshot ledger: %w", err)
	}
	ingestLedgerRaw, err := json.Marshal(metadata.IngestSnapshotLedger)
	if err != nil {
		return fmt.Errorf("marshal ingest snapshot ledger: %w", err)
	}
	descriptorRaw, err := json.Marshal(metadata.SnapshotDescriptors)
	if err != nil {
		return fmt.Errorf("marshal snapshot descriptors: %w", err)
	}
	updatePolicyRaw := ""
	if metadata.UpdatePolicy != nil {
		if err := metadata.UpdatePolicy.Validate(); err != nil {
			return fmt.Errorf("validate update policy: %w", err)
		}
		policyRaw, err := json.Marshal(metadata.UpdatePolicy)
		if err != nil {
			return fmt.Errorf("marshal update policy: %w", err)
		}
		updatePolicyRaw = string(policyRaw)
	}
	builder := &strings.Builder{}
	deleteBuilder := &strings.Builder{}
	projectSnapshotUIDs, err := s.lookupProjectSnapshotUIDs(ctx, metadata.ArtifactRef)
	if err != nil {
		return fmt.Errorf("lookup project snapshots: %w", err)
	}
	writeType(builder, subject, "artifact.Metadata")
	writeArtifactIdentity(builder, subject, metadata.ArtifactRef)
	writeString(builder, subject, "source_id", metadata.SourceID)
	writeString(builder, subject, "source_kind", string(metadata.SourceKind))
	writeString(builder, subject, "source_ref", sourceRefValue(metadata.SourceID, metadata.ArtifactRef.Branch))
	writeOptionalMetadataString(builder, deleteBuilder, subject, "source_url", metadata.SourceURL)
	writeString(builder, subject, "artifact_kind", string(metadata.ArtifactKind))
	writeOptionalMetadataString(builder, deleteBuilder, subject, "artifact_subpath", metadata.ArtifactSubpath)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "update_policy", updatePolicyRaw)
	writeString(builder, subject, "language", string(metadata.Language))
	writeInt(builder, subject, "current_snapshot", metadata.CurrentSnapshot)
	writeString(builder, subject, "snapshot_ledger", string(ledgerRaw))
	writeInt(builder, subject, "ingest_snapshot", metadata.IngestSnapshot)
	writeString(builder, subject, "ingest_snapshot_ledger", string(ingestLedgerRaw))
	writeString(builder, subject, "snapshot_descriptors", string(descriptorRaw))
	writeOptionalMetadataString(builder, deleteBuilder, subject, "last_processed_commit", metadata.LastProcessedCommit)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "target_commit", metadata.TargetCommit)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "last_processed_tag", metadata.LastProcessedTag)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "last_structural_commit", metadata.LastStructuralCommit)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "last_embedding_commit", metadata.LastEmbeddingCommit)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "last_enrichment_commit", metadata.LastEnrichmentCommit)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "latest_tag", metadata.LatestTag)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "latest_release", metadata.LatestRelease)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "module_version", metadata.ModuleVersion)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "git_describe", metadata.GitDescribe)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "readme_markdown", metadata.ReadmeMarkdown)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "top_level_markdown_docs", metadata.TopLevelMarkdownDocs)
	writeOptionalMetadataTime(builder, deleteBuilder, subject, "processed_at", metadata.ProcessedAt)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "ingest_version", metadata.IngestVersion)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "schema_rev", metadata.SchemaRev)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "enrichment_models", metadata.EnrichmentModels)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "embedding_model", metadata.EmbeddingModel)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "enrichment_mode", metadata.EnrichmentMode)
	writeBool(builder, subject, "summary_available", metadata.SummaryAvailable)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "embedding_mode", metadata.EmbeddingMode)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "enrichment_status", string(metadata.EnrichmentStatus))
	writeOptionalMetadataString(builder, deleteBuilder, subject, "enrichment_error", metadata.EnrichmentError)
	writeOptionalMetadataTime(builder, deleteBuilder, subject, "enrichment_started_at", metadata.EnrichmentStartedAt)
	writeOptionalMetadataTime(builder, deleteBuilder, subject, "enrichment_ended_at", metadata.EnrichmentEndedAt)
	writeOptionalMetadataString(builder, deleteBuilder, subject, "llm_cost_summary", metadata.LLMCostSummary)
	writeDeletePredicateIfUID(deleteBuilder, subject, "repo_project_snapshots")
	for _, uid := range projectSnapshotUIDs {
		if object := uidSubject(uid); object != "" {
			fmt.Fprintf(builder, "%s <repo_project_snapshots> %s .\n", subject, object)
		}
	}
	deleteNQuads := strings.TrimSpace(deleteBuilder.String())
	if deleteNQuads != "" && strings.HasPrefix(subject, "<") {
		if err := client.DeleteNQuads(ctx, deleteNQuads); err != nil {
			return fmt.Errorf("clear repo metadata: %w", err)
		}
	}
	nquads := strings.TrimSpace(builder.String())
	if nquads == "" {
		return nil
	}
	if err := client.MutateNQuads(ctx, nquads); err != nil {
		return fmt.Errorf("upsert repo metadata: %w", err)
	}
	return nil
}

// writeOptionalMetadataString writes a metadata string or deletes the predicate when the value is empty.
func writeOptionalMetadataString(builder *strings.Builder, deleteBuilder *strings.Builder, subject string, predicate string, value string) {
	if strings.TrimSpace(value) != "" {
		writeString(builder, subject, predicate, value)
		return
	}
	writeDeletePredicateIfUID(deleteBuilder, subject, predicate)
}

// writeOptionalMetadataTime writes a metadata timestamp or deletes the predicate when the value is zero.
func writeOptionalMetadataTime(builder *strings.Builder, deleteBuilder *strings.Builder, subject string, predicate string, value time.Time) {
	if !value.IsZero() {
		writeTime(builder, subject, predicate, value)
		return
	}
	writeDeletePredicateIfUID(deleteBuilder, subject, predicate)
}

// writeDeletePredicateIfUID deletes a predicate only when the subject is an existing UID subject.
func writeDeletePredicateIfUID(builder *strings.Builder, subject string, predicate string) {
	if builder == nil || !strings.HasPrefix(strings.TrimSpace(subject), "<") {
		return
	}
	writeDeletePredicate(builder, subject, predicate)
}

// lookupProjectSnapshotUIDs returns all project node UIDs currently stored for one artifact lineage.
func (s *Storage) lookupProjectSnapshotUIDs(ctx context.Context, artifactRef core.ArtifactRef) ([]string, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	filter := joinFilterClauses("type(code.Project)", artifactBranchFilter(artifactRef))
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) {
			uid
		}
	}`, artifactRefValue(artifactRef), filter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return nil, fmt.Errorf("query project snapshots: %w", err)
	}
	var result struct {
		Q []struct {
			UID string `json:"uid"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("decode project snapshots: %w", err)
	}
	uids := make([]string, 0, len(result.Q))
	for _, row := range result.Q {
		if uid := strings.TrimSpace(row.UID); uid != "" {
			uids = append(uids, uid)
		}
	}
	return uids, nil
}

// LoadArtifactIndex loads the activation index for an artifact_id when present.
func (s *Storage) LoadArtifactIndex(ctx context.Context, artifactID string) (core.ArtifactIndex, bool, error) {
	if s == nil {
		return core.ArtifactIndex{}, false, fmt.Errorf("storage is nil")
	}
	artifactID = strings.TrimSpace(artifactID)
	if artifactID == "" {
		return core.ArtifactIndex{}, false, fmt.Errorf("artifact_id is empty")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return core.ArtifactIndex{}, false, err
	}
	query := fmt.Sprintf(`{
		q(func: eq(artifact_id, %q)) @filter(type(artifact.Index)) {
			source_id
			source_kind
			source_url
			artifact_id
			artifact_kind
			artifact_subpath
			language
			default_branch
			index_json
			updated_at
		}
	}`, artifactID)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return core.ArtifactIndex{}, false, fmt.Errorf("query repo index: %w", err)
	}
	var result struct {
		Q []struct {
			SourceID        string `json:"source_id"`
			SourceKind      string `json:"source_kind"`
			SourceURL       string `json:"source_url"`
			ArtifactID      string `json:"artifact_id"`
			ArtifactKind    string `json:"artifact_kind"`
			ArtifactSubpath string `json:"artifact_subpath"`
			Language        string `json:"language"`
			DefaultBranch   string `json:"default_branch"`
			IndexJSON       string `json:"index_json"`
			UpdatedAt       string `json:"updated_at"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return core.ArtifactIndex{}, false, fmt.Errorf("decode repo index: %w", err)
	}
	if len(result.Q) == 0 {
		return core.ArtifactIndex{}, false, nil
	}
	node := result.Q[0]
	index := core.ArtifactIndex{
		SourceID:        node.SourceID,
		SourceKind:      core.SourceKind(node.SourceKind),
		SourceURL:       node.SourceURL,
		ArtifactID:      node.ArtifactID,
		ArtifactKind:    core.ArtifactKind(node.ArtifactKind),
		ArtifactSubpath: node.ArtifactSubpath,
		Language:        core.Language(node.Language),
		DefaultBranch:   node.DefaultBranch,
	}
	if strings.TrimSpace(node.IndexJSON) != "" {
		if err := json.Unmarshal([]byte(node.IndexJSON), &index); err != nil {
			return core.ArtifactIndex{}, false, fmt.Errorf("decode index_json: %w", err)
		}
	}
	if strings.TrimSpace(node.UpdatedAt) != "" {
		if parsed, err := time.Parse(time.RFC3339Nano, node.UpdatedAt); err == nil {
			index.UpdatedAt = parsed
		}
	}
	if index.ArtifactID == "" {
		index.ArtifactID = node.ArtifactID
	}
	if index.DefaultBranch == "" {
		index.DefaultBranch = node.DefaultBranch
	}
	return index, true, nil
}

// UpsertArtifactIndex writes the activation index for an artifact_id.
func (s *Storage) UpsertArtifactIndex(ctx context.Context, index core.ArtifactIndex) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	artifactID := strings.TrimSpace(index.ArtifactID)
	if artifactID == "" {
		return fmt.Errorf("artifact_id is empty")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	query := fmt.Sprintf(`{
		q(func: eq(artifact_id, %q)) @filter(type(artifact.Index)) { uid }
	}`, artifactID)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return fmt.Errorf("query repo index: %w", err)
	}
	var result struct {
		Q []struct {
			UID string `json:"uid"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return fmt.Errorf("decode repo index: %w", err)
	}
	subject := "_:index"
	if len(result.Q) > 0 && result.Q[0].UID != "" {
		subject = "<" + result.Q[0].UID + ">"
	}
	indexRaw, err := json.Marshal(index)
	if err != nil {
		return fmt.Errorf("marshal index_json: %w", err)
	}
	builder := &strings.Builder{}
	writeType(builder, subject, "artifact.Index")
	writeString(builder, subject, "source_id", index.SourceID)
	writeString(builder, subject, "source_kind", string(index.SourceKind))
	writeString(builder, subject, "source_url", index.SourceURL)
	writeString(builder, subject, "artifact_id", artifactID)
	writeString(builder, subject, "artifact_kind", string(index.ArtifactKind))
	writeString(builder, subject, "artifact_subpath", index.ArtifactSubpath)
	writeString(builder, subject, "language", string(index.Language))
	writeString(builder, subject, "default_branch", index.DefaultBranch)
	writeString(builder, subject, "index_json", string(indexRaw))
	writeTime(builder, subject, "updated_at", index.UpdatedAt)
	nquads := strings.TrimSpace(builder.String())
	if nquads == "" {
		return nil
	}
	if err := client.MutateNQuads(ctx, nquads); err != nil {
		return fmt.Errorf("upsert repo index: %w", err)
	}
	return nil
}

// DeleteArtifactIndex removes the activation index for an artifact_id.
func (s *Storage) DeleteArtifactIndex(ctx context.Context, artifactID string) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	artifactID = strings.TrimSpace(artifactID)
	if artifactID == "" {
		return fmt.Errorf("artifact_id is empty")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	query := fmt.Sprintf(`{
		q(func: eq(artifact_id, %q)) @filter(type(artifact.Index)) { uid }
	}`, artifactID)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return fmt.Errorf("query repo index: %w", err)
	}
	var result struct {
		Q []struct {
			UID string `json:"uid"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return fmt.Errorf("decode repo index: %w", err)
	}
	if len(result.Q) == 0 {
		return nil
	}
	builder := &strings.Builder{}
	for _, node := range result.Q {
		if node.UID == "" {
			continue
		}
		fmt.Fprintf(builder, "<%s> * * .\n", node.UID)
	}
	nquads := strings.TrimSpace(builder.String())
	if nquads == "" {
		return nil
	}
	if err := client.DeleteNQuads(ctx, nquads); err != nil {
		return fmt.Errorf("delete repo index: %w", err)
	}
	return nil
}

// ClearRunID clears run_id values for nodes in the artifact_ref/run_id scope.
func (s *Storage) ClearRunID(ctx context.Context, repoRef core.ArtifactRef, runID string) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	runID = strings.TrimSpace(runID)
	if repoRef.ArtifactID == "" || runID == "" {
		return nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	filter := joinFilterClauses(
		fmt.Sprintf("eq(run_id, %q)", runID),
		"(type(code.Project) OR type(code.Package) OR type(code.Block))",
		artifactBranchFilter(repoRef),
	)
	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(%s) {
			uid
		}
	}`, artifactRefValue(repoRef), filter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return fmt.Errorf("query run nodes: %w", err)
	}
	var result struct {
		Q []struct {
			UID string `json:"uid"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return fmt.Errorf("decode run nodes: %w", err)
	}
	if len(result.Q) == 0 {
		return nil
	}
	builder := &strings.Builder{}
	for _, node := range result.Q {
		if node.UID == "" {
			continue
		}
		writeDeletePredicate(builder, "<"+node.UID+">", "run_id")
	}
	nquads := strings.TrimSpace(builder.String())
	if nquads == "" {
		return nil
	}
	if err := client.DeleteNQuads(ctx, nquads); err != nil {
		return fmt.Errorf("clear run_id: %w", err)
	}
	return nil
}

// CopyBranch duplicates all code nodes and edges from source to target with new UIDs.
func (s *Storage) CopyBranch(ctx context.Context, source core.ArtifactRef, target core.ArtifactRef) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	if source.ArtifactID == "" || target.ArtifactID == "" {
		return fmt.Errorf("artifact_id is empty")
	}
	if source.String() == target.String() {
		return fmt.Errorf("source and target artifact_ref are identical")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	filter := joinFilterClauses(
		"(type(code.Project) OR type(code.Package) OR type(code.Block))",
		artifactBranchFilter(source),
	)
	query := fmt.Sprintf(`{
		nodes(func: eq(artifact_ref, %q)) @filter(%s) {
			uid
			dgraph.type
			source_id
			source_kind
			source_ref
			source_url
			artifact_id
			artifact_kind
			branch
			artifact_ref
			artifact_subpath
			language
			code_unit_kind
			id
			node_domain
			parent_id
			contains_ids
			internal
			is_test
			version_start
			version_end
			version_semver_str
			version_timestamp
			snapshot_start
			snapshot_end
			introduced_version
			introduced_commit
			definition_version_start
			definition_version_end
			definition_snapshot_start
			definition_snapshot_end
			definition_commit_start
			definition_commit_end
			commit_timestamp_end
			latest_commit
			commit_membership
			go_version
			build_goos
			build_goarch
			build_tags
			content
			summary
			summary_embedding
			content_embedding
			docstring
			docstring_embedding
			docstring_accuracy
			docstring_completeness
			important_comments
			important_comment_types
			summary_context_ids
			summary_child_context_ids
			summary_dep_project_ids
			summary_dep_package_ids
			summary_dep_stdlib_ids
			summary_dep_third_party_ids
			visibility
			block_kind
			file_path
			scc_id
			scc_size
			level
			receiver_type_id
			depends_on_ids
			defines_value_of_id
			import_aliases
			deps_project
			deps_package
			deps_third_party
			deps_stdlib
			deps_package_versions
			deps_third_party_versions
			deps_stdlib_versions
			dependency_relations_project
			dependency_relations_third_party
			dependency_relations_stdlib
			external_docs
			enriched
			enriched_at
			enrichment_model
			enrichment_run_id
			code.contains { uid id }
			code.depends_on @facets { uid id }
			code.depends_on_package @facets { uid id }
			code.defines_value_of @facets { uid id }
		}
	}`, artifactRefValue(source), filter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return fmt.Errorf("query branch nodes: %w", err)
	}
	type edgeRef struct {
		UID string `json:"uid"`
		ID  string `json:"id"`
		// Facets for code.depends_on
		Async    bool `json:"code.depends_on|async"`
		Deferred bool `json:"code.depends_on|deferred"`
		Line     int  `json:"code.depends_on|line"`
		Column   int  `json:"code.depends_on|col"`
		// Facets for code.depends_on_package
		ModuleVersion string `json:"code.depends_on_package|module_version"`
	}
	type copyNode struct {
		UID                        string    `json:"uid"`
		Types                      []string  `json:"dgraph.type"`
		SourceID                   string    `json:"source_id"`
		SourceKind                 string    `json:"source_kind"`
		SourceRef                  string    `json:"source_ref"`
		SourceURL                  string    `json:"source_url"`
		ArtifactID                 string    `json:"artifact_id"`
		ArtifactKind               string    `json:"artifact_kind"`
		Branch                     string    `json:"branch"`
		ArtifactRef                string    `json:"artifact_ref"`
		ArtifactSubpath            string    `json:"artifact_subpath"`
		Language                   string    `json:"language"`
		CodeUnitKind               string    `json:"code_unit_kind"`
		ID                         string    `json:"id"`
		NodeDomain                 string    `json:"node_domain"`
		ParentID                   string    `json:"parent_id"`
		ContainsIDs                []string  `json:"contains_ids"`
		Internal                   bool      `json:"internal"`
		IsTest                     bool      `json:"is_test"`
		VersionStart               int64     `json:"version_start"`
		VersionEnd                 int64     `json:"version_end"`
		VersionSemverStr           string    `json:"version_semver_str"`
		VersionTimestamp           int64     `json:"version_timestamp"`
		SnapshotStart              int64     `json:"snapshot_start"`
		SnapshotEnd                int64     `json:"snapshot_end"`
		IntroducedVersion          int64     `json:"introduced_version"`
		IntroducedCommit           string    `json:"introduced_commit"`
		DefinitionVersionStart     int64     `json:"definition_version_start"`
		DefinitionVersionEnd       int64     `json:"definition_version_end"`
		DefinitionSnapshotStart    int64     `json:"definition_snapshot_start"`
		DefinitionSnapshotEnd      int64     `json:"definition_snapshot_end"`
		DefinitionCommitStart      string    `json:"definition_commit_start"`
		DefinitionCommitEnd        string    `json:"definition_commit_end"`
		CommitTimestampEnd         int64     `json:"commit_timestamp_end"`
		LatestCommit               string    `json:"latest_commit"`
		CommitMembership           []string  `json:"commit_membership"`
		GoVersion                  string    `json:"go_version"`
		BuildGoos                  []string  `json:"build_goos"`
		BuildGoarch                []string  `json:"build_goarch"`
		BuildTags                  []string  `json:"build_tags"`
		Content                    string    `json:"content"`
		Summary                    string    `json:"summary"`
		SummaryEmbedding           []float64 `json:"summary_embedding"`
		ContentEmbedding           []float64 `json:"content_embedding"`
		Docstring                  string    `json:"docstring"`
		DocstringEmbedding         []float64 `json:"docstring_embedding"`
		DocstringAccuracy          string    `json:"docstring_accuracy"`
		DocstringCompleteness      string    `json:"docstring_completeness"`
		ImportantComments          string    `json:"important_comments"`
		ImportantCommentTypes      []string  `json:"important_comment_types"`
		SummaryContextIDs          []string  `json:"summary_context_ids"`
		SummaryChildContextIDs     []string  `json:"summary_child_context_ids"`
		SummaryDepProjectIDs       []string  `json:"summary_dep_project_ids"`
		SummaryDepPackageIDs       []string  `json:"summary_dep_package_ids"`
		SummaryDepStdlibIDs        []string  `json:"summary_dep_stdlib_ids"`
		SummaryDepThirdPartyIDs    []string  `json:"summary_dep_third_party_ids"`
		Visibility                 string    `json:"visibility"`
		BlockKind                  string    `json:"block_kind"`
		FilePath                   string    `json:"file_path"`
		SCCID                      string    `json:"scc_id"`
		SCCSize                    int       `json:"scc_size"`
		Level                      int       `json:"level"`
		ReceiverTypeID             string    `json:"receiver_type_id"`
		DependsOnIDs               []string  `json:"depends_on_ids"`
		DefinesValueOfID           string    `json:"defines_value_of_id"`
		ImportAliases              string    `json:"import_aliases"`
		DepsProject                []string  `json:"deps_project"`
		DepsPackage                []string  `json:"deps_package"`
		DepsThirdParty             []string  `json:"deps_third_party"`
		DepsStdlib                 []string  `json:"deps_stdlib"`
		DepsPackageVersions        string    `json:"deps_package_versions"`
		DepsThirdPartyVersions     string    `json:"deps_third_party_versions"`
		DepsStdlibVersions         string    `json:"deps_stdlib_versions"`
		DependencyRelationsProject string    `json:"dependency_relations_project"`
		DependencyRelationsThird   string    `json:"dependency_relations_third_party"`
		DependencyRelationsStdlib  string    `json:"dependency_relations_stdlib"`
		ExternalDocs               string    `json:"external_docs"`
		Enriched                   bool      `json:"enriched"`
		EnrichedAt                 string    `json:"enriched_at"`
		EnrichmentModel            string    `json:"enrichment_model"`
		EnrichmentRunID            string    `json:"enrichment_run_id"`
		Contains                   []edgeRef `json:"code.contains"`
		DependsOn                  []edgeRef `json:"code.depends_on"`
		DependsOnPackage           []edgeRef `json:"code.depends_on_package"`
		DefinesValueOf             []edgeRef `json:"code.defines_value_of"`
	}
	var result struct {
		Nodes []copyNode `json:"nodes"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return fmt.Errorf("decode branch nodes: %w", err)
	}
	if len(result.Nodes) == 0 {
		return fmt.Errorf("no nodes found for %s", source.String())
	}
	uidToBlank := make(map[string]string)
	blankFor := func(uid string) string {
		if uid == "" {
			return ""
		}
		if val, ok := uidToBlank[uid]; ok {
			return val
		}
		blank := fmt.Sprintf("_:n%d", len(uidToBlank)+1)
		uidToBlank[uid] = blank
		return blank
	}
	for _, node := range result.Nodes {
		if strings.TrimSpace(node.UID) == "" {
			return fmt.Errorf("copy branch: node uid missing for id %q", node.ID)
		}
		blankFor(node.UID)
	}
	builder := &strings.Builder{}
	for _, node := range result.Nodes {
		subject := blankFor(node.UID)
		for _, typ := range node.Types {
			if strings.TrimSpace(typ) != "" {
				writeType(builder, subject, typ)
			}
		}
		writeArtifactIdentity(builder, subject, core.ArtifactRef{ArtifactID: target.ArtifactID, Branch: target.Branch})
		writeString(builder, subject, "source_id", node.SourceID)
		writeString(builder, subject, "source_kind", node.SourceKind)
		writeString(builder, subject, "source_ref", sourceRefValue(node.SourceID, target.Branch))
		writeString(builder, subject, "source_url", node.SourceURL)
		writeString(builder, subject, "artifact_kind", node.ArtifactKind)
		writeString(builder, subject, "artifact_subpath", node.ArtifactSubpath)
		writeString(builder, subject, "language", node.Language)
		writeString(builder, subject, "code_unit_kind", node.CodeUnitKind)
		writeString(builder, subject, "id", node.ID)
		writeString(builder, subject, "node_domain", node.NodeDomain)
		writeString(builder, subject, "parent_id", node.ParentID)
		writeStrings(builder, subject, "contains_ids", node.ContainsIDs)
		writeBool(builder, subject, "internal", node.Internal)
		writeBool(builder, subject, "is_test", node.IsTest)
		writeInt(builder, subject, "version_start", node.VersionStart)
		writeInt(builder, subject, "version_end", node.VersionEnd)
		writeString(builder, subject, "version_semver_str", node.VersionSemverStr)
		writeInt(builder, subject, "version_timestamp", node.VersionTimestamp)
		writeInt(builder, subject, "snapshot_start", node.SnapshotStart)
		writeInt(builder, subject, "snapshot_end", node.SnapshotEnd)
		writeInt(builder, subject, "introduced_version", node.IntroducedVersion)
		writeString(builder, subject, "introduced_commit", node.IntroducedCommit)
		writeInt(builder, subject, "definition_version_start", node.DefinitionVersionStart)
		writeInt(builder, subject, "definition_version_end", node.DefinitionVersionEnd)
		writeInt(builder, subject, "definition_snapshot_start", node.DefinitionSnapshotStart)
		writeInt(builder, subject, "definition_snapshot_end", node.DefinitionSnapshotEnd)
		writeString(builder, subject, "definition_commit_start", node.DefinitionCommitStart)
		writeString(builder, subject, "definition_commit_end", node.DefinitionCommitEnd)
		writeInt(builder, subject, "commit_timestamp_end", node.CommitTimestampEnd)
		writeString(builder, subject, "latest_commit", node.LatestCommit)
		writeCommitMembership(builder, subject, node.LatestCommit, node.CommitMembership)
		writeString(builder, subject, "go_version", node.GoVersion)
		writeStrings(builder, subject, "build_goos", node.BuildGoos)
		writeStrings(builder, subject, "build_goarch", node.BuildGoarch)
		writeStrings(builder, subject, "build_tags", node.BuildTags)
		writeString(builder, subject, "content", node.Content)
		writeString(builder, subject, "summary", node.Summary)
		if err := writeVector(builder, subject, "summary_embedding", float64To32(node.SummaryEmbedding)); err != nil {
			return fmt.Errorf("copy branch summary_embedding: %w", err)
		}
		if err := writeVector(builder, subject, "content_embedding", float64To32(node.ContentEmbedding)); err != nil {
			return fmt.Errorf("copy branch content_embedding: %w", err)
		}
		writeString(builder, subject, "docstring", node.Docstring)
		if err := writeVector(builder, subject, "docstring_embedding", float64To32(node.DocstringEmbedding)); err != nil {
			return fmt.Errorf("copy branch docstring_embedding: %w", err)
		}
		writeString(builder, subject, "docstring_accuracy", node.DocstringAccuracy)
		writeString(builder, subject, "docstring_completeness", node.DocstringCompleteness)
		writeString(builder, subject, "important_comments", node.ImportantComments)
		writeStrings(builder, subject, "important_comment_types", node.ImportantCommentTypes)
		writeStrings(builder, subject, "summary_context_ids", node.SummaryContextIDs)
		writeStrings(builder, subject, "summary_child_context_ids", node.SummaryChildContextIDs)
		writeStrings(builder, subject, "summary_dep_project_ids", node.SummaryDepProjectIDs)
		writeStrings(builder, subject, "summary_dep_package_ids", node.SummaryDepPackageIDs)
		writeStrings(builder, subject, "summary_dep_stdlib_ids", node.SummaryDepStdlibIDs)
		writeStrings(builder, subject, "summary_dep_third_party_ids", node.SummaryDepThirdPartyIDs)
		writeString(builder, subject, "visibility", node.Visibility)
		writeString(builder, subject, "block_kind", node.BlockKind)
		writeString(builder, subject, "file_path", node.FilePath)
		writeString(builder, subject, "scc_id", node.SCCID)
		writeInt(builder, subject, "scc_size", int64(node.SCCSize))
		writeInt(builder, subject, "level", int64(node.Level))
		writeString(builder, subject, "receiver_type_id", node.ReceiverTypeID)
		writeStrings(builder, subject, "depends_on_ids", node.DependsOnIDs)
		writeString(builder, subject, "defines_value_of_id", node.DefinesValueOfID)
		writeString(builder, subject, "import_aliases", node.ImportAliases)
		writeStrings(builder, subject, "deps_project", node.DepsProject)
		writeStrings(builder, subject, "deps_package", node.DepsPackage)
		writeStrings(builder, subject, "deps_third_party", node.DepsThirdParty)
		writeStrings(builder, subject, "deps_stdlib", node.DepsStdlib)
		writeString(builder, subject, "deps_package_versions", node.DepsPackageVersions)
		writeString(builder, subject, "deps_third_party_versions", node.DepsThirdPartyVersions)
		writeString(builder, subject, "deps_stdlib_versions", node.DepsStdlibVersions)
		writeString(builder, subject, "dependency_relations_project", node.DependencyRelationsProject)
		writeString(builder, subject, "dependency_relations_third_party", node.DependencyRelationsThird)
		writeString(builder, subject, "dependency_relations_stdlib", node.DependencyRelationsStdlib)
		writeString(builder, subject, "external_docs", node.ExternalDocs)
		writeBool(builder, subject, "enriched", node.Enriched)
		if strings.TrimSpace(node.EnrichedAt) != "" {
			if parsed, err := time.Parse(time.RFC3339Nano, node.EnrichedAt); err == nil {
				writeTime(builder, subject, "enriched_at", parsed)
			}
		}
		writeString(builder, subject, "enrichment_model", node.EnrichmentModel)
		writeString(builder, subject, "enrichment_run_id", node.EnrichmentRunID)
	}
	for _, node := range result.Nodes {
		from := blankFor(node.UID)
		for _, edge := range node.Contains {
			if strings.TrimSpace(edge.UID) == "" {
				return fmt.Errorf("copy branch: contains edge missing uid for %q", node.ID)
			}
			to := blankFor(edge.UID)
			fmt.Fprintf(builder, "%s <code.contains> %s .\n", from, to)
		}
		for _, dep := range node.DependsOn {
			if strings.TrimSpace(dep.UID) == "" {
				return fmt.Errorf("copy branch: depends_on edge missing uid for %q", node.ID)
			}
			to := blankFor(dep.UID)
			facets := formatFacets(dep.Async, dep.Deferred, dep.Line, dep.Column)
			fmt.Fprintf(builder, "%s <code.depends_on> %s%s .\n", from, to, facets)
		}
		for _, dep := range node.DependsOnPackage {
			if strings.TrimSpace(dep.UID) == "" {
				return fmt.Errorf("copy branch: depends_on_package edge missing uid for %q", node.ID)
			}
			to := blankFor(dep.UID)
			facets := formatPackageFacets(dep.ModuleVersion)
			fmt.Fprintf(builder, "%s <code.depends_on_package> %s%s .\n", from, to, facets)
		}
		for _, dep := range node.DefinesValueOf {
			if strings.TrimSpace(dep.UID) == "" {
				return fmt.Errorf("copy branch: defines_value_of edge missing uid for %q", node.ID)
			}
			to := blankFor(dep.UID)
			fmt.Fprintf(builder, "%s <code.defines_value_of> %s .\n", from, to)
		}
	}
	nquads := strings.TrimSpace(builder.String())
	if nquads == "" {
		return nil
	}
	if err := client.MutateNQuads(ctx, nquads); err != nil {
		return fmt.Errorf("copy branch: %w", err)
	}
	return nil
}

// DeleteBranch removes all code nodes and activation metadata for the artifact_ref.
func (s *Storage) DeleteBranch(ctx context.Context, repoRef core.ArtifactRef) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	if repoRef.ArtifactID == "" {
		return fmt.Errorf("artifact_ref artifact_id is empty")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	filter := joinFilterClauses(
		"(type(code.Project) OR type(code.Package) OR type(code.Block) OR type(artifact.Metadata) OR type(ingest.Task))",
		artifactBranchFilter(repoRef),
	)
	query := fmt.Sprintf(`{
		nodes(func: eq(artifact_ref, %q)) @filter(%s) {
			uid
		}
	}`, artifactRefValue(repoRef), filter)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return fmt.Errorf("query branch delete: %w", err)
	}
	var result struct {
		Nodes []struct {
			UID string `json:"uid"`
		} `json:"nodes"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return fmt.Errorf("decode branch delete: %w", err)
	}
	if len(result.Nodes) == 0 {
		return nil
	}
	builder := &strings.Builder{}
	for _, node := range result.Nodes {
		if node.UID == "" {
			continue
		}
		fmt.Fprintf(builder, "<%s> * * .\n", node.UID)
	}
	nquads := strings.TrimSpace(builder.String())
	if nquads == "" {
		return nil
	}
	if err := client.DeleteNQuads(ctx, nquads); err != nil {
		return fmt.Errorf("delete branch: %w", err)
	}
	return nil
}
