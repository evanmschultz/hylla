package artifact

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/service/scope"
)

// ArtifactListItem captures one artifact list row for the list MCP tool
// surface. All 21 fields mirror the internal repoListItem definition in
// internal/cli/mcp_tools.go; the Source field identifies the DQL type that
// produced the row.
type ArtifactListItem struct {
	// ArtifactRef is the artifact-level identifier.
	ArtifactRef string `json:"artifact_ref"`
	// Branch is the git branch for this row.
	Branch string `json:"branch,omitempty"`
	// CurrentSnapshot is the activated snapshot number.
	CurrentSnapshot int64 `json:"current_snapshot,omitempty"`
	// IngestSnapshot is the latest structural snapshot.
	IngestSnapshot int64 `json:"ingest_snapshot,omitempty"`
	// LLMCostSummary is the decoded latest-run and lineage cost rollup.
	LLMCostSummary *core.LLMCostSummary `json:"llm_cost_summary,omitempty"`
	// LatestTag is the latest reachable git tag.
	LatestTag string `json:"latest_tag,omitempty"`
	// LatestRelease is the latest GitHub release tag.
	LatestRelease string `json:"latest_release,omitempty"`
	// SourceURL is the canonical source URL when known.
	SourceURL string `json:"source_url,omitempty"`
	// ArtifactSubpath is the artifact path relative to the source root.
	ArtifactSubpath string `json:"artifact_subpath,omitempty"`
	// TargetCommit is the currently targeted commit hash.
	TargetCommit string `json:"target_commit,omitempty"`
	// LastProcessedCommit is the last activated commit hash.
	LastProcessedCommit string `json:"last_processed_commit,omitempty"`
	// LastProcessedTag is the last activated tag, when applicable.
	LastProcessedTag string `json:"last_processed_tag,omitempty"`
	// LastStructuralCommit is the latest structurally ingested commit.
	LastStructuralCommit string `json:"last_structural_commit,omitempty"`
	// ModuleVersion is the module version observed at ingest time.
	ModuleVersion string `json:"module_version,omitempty"`
	// GitDescribe is the git describe output observed at ingest time.
	GitDescribe string `json:"git_describe,omitempty"`
	// UpdatePolicy is the configured update policy for this artifact.
	UpdatePolicy string `json:"update_policy,omitempty"`
	// EnrichmentMode reports structural_only|embeddings_only|full_enrichment.
	EnrichmentMode string `json:"enrichment_mode,omitempty"`
	// EnrichmentStatus reports the latest enrichment lifecycle state.
	EnrichmentStatus string `json:"enrichment_status,omitempty"`
	// SummaryAvailable reports whether summaries are available.
	SummaryAvailable bool `json:"summary_available,omitempty"`
	// ProcessedAt is the latest ingest timestamp.
	ProcessedAt string `json:"processed_at,omitempty"`
	// Source identifies the DQL type that produced this row: "artifact.Metadata"
	// for the primary path, "code.Project" for the fallback path.
	Source string `json:"source"`
}

// repoListMetadataRow captures one raw artifact.Metadata row as returned by
// a DQL list query. All fields are plain value types; the LLMCostSummary field
// is stored as a JSON string in Dgraph and decoded separately after unmarshal.
type repoListMetadataRow struct {
	ArtifactRef          string `json:"artifact_ref"`
	Branch               string `json:"branch,omitempty"`
	CurrentSnapshot      int64  `json:"current_snapshot,omitempty"`
	IngestSnapshot       int64  `json:"ingest_snapshot,omitempty"`
	LLMCostSummary       string `json:"llm_cost_summary,omitempty"`
	LatestTag            string `json:"latest_tag,omitempty"`
	LatestRelease        string `json:"latest_release,omitempty"`
	SourceURL            string `json:"source_url,omitempty"`
	ArtifactSubpath      string `json:"artifact_subpath,omitempty"`
	TargetCommit         string `json:"target_commit,omitempty"`
	LastProcessedCommit  string `json:"last_processed_commit,omitempty"`
	LastProcessedTag     string `json:"last_processed_tag,omitempty"`
	LastStructuralCommit string `json:"last_structural_commit,omitempty"`
	ModuleVersion        string `json:"module_version,omitempty"`
	GitDescribe          string `json:"git_describe,omitempty"`
	UpdatePolicy         string `json:"update_policy,omitempty"`
	EnrichmentMode       string `json:"enrichment_mode,omitempty"`
	EnrichmentStatus     string `json:"enrichment_status,omitempty"`
	SummaryAvailable     bool   `json:"summary_available,omitempty"`
	ProcessedAt          string `json:"processed_at,omitempty"`
}

// BuildListMetadataQuery returns the DQL query string for listing artifact
// metadata rows. The limit parameter controls the maximum number of results
// returned by the query.
func BuildListMetadataQuery(limit int) string {
	return fmt.Sprintf(`{
  repos(func: type(artifact.Metadata), first: %d) {
    artifact_ref
    branch
    current_snapshot
    ingest_snapshot
    llm_cost_summary
    latest_tag
    latest_release
    source_url
    artifact_subpath
    target_commit
    last_processed_commit
    last_processed_tag
    last_structural_commit
    module_version
    git_describe
    update_policy
    enrichment_mode
    enrichment_status
    summary_available
    processed_at
  }
}`, limit)
}

// BuildListProjectFallbackQuery returns the DQL query string for listing
// latest project repo refs. It is used as a fallback when no artifact.Metadata
// rows are found. The limit parameter controls the maximum number of results.
func BuildListProjectFallbackQuery(limit int) string {
	return fmt.Sprintf(`{
  projects(func: type(code.Project), first: %d) @filter(%s) {
    artifact_ref
    branch
  }
}`, limit, scope.LatestVersionFilter())
}

// artifactBranchKey builds a stable deduplication map key for artifact+branch rows.
// Both components are trimmed of surrounding whitespace and joined by a NUL byte
// to prevent ambiguous collisions.
func artifactBranchKey(artifactRef string, branch string) string {
	return strings.TrimSpace(artifactRef) + "\x00" + strings.TrimSpace(branch)
}

// decodeListMetadata parses an artifact.Metadata query response into a
// deduplicated slice of ArtifactListItem. Handles both top-level and
// {"data":{"repos":[...]}} wrapped response shapes. Rows with an empty
// artifact_ref are skipped; duplicate artifact+branch pairs are collapsed to
// the first occurrence. The LLMCostSummary field is decoded from its stored
// JSON string form into a structured pointer.
func decodeListMetadata(raw []byte) ([]ArtifactListItem, error) {
	type payload struct {
		Repos []repoListMetadataRow `json:"repos"`
		Data  struct {
			Repos []repoListMetadataRow `json:"repos"`
		} `json:"data"`
		Errors []struct {
			Message string `json:"message"`
		} `json:"errors"`
	}
	var decoded payload
	if len(raw) == 0 {
		return nil, nil
	}
	if err := json.Unmarshal(raw, &decoded); err != nil {
		return nil, fmt.Errorf("decode artifact metadata list response: %w", err)
	}
	if len(decoded.Errors) > 0 {
		return nil, fmt.Errorf("artifact metadata list query error: %s", strings.TrimSpace(decoded.Errors[0].Message))
	}
	rows := decoded.Repos
	if len(rows) == 0 && len(decoded.Data.Repos) > 0 {
		rows = decoded.Data.Repos
	}
	deduped := make([]ArtifactListItem, 0, len(rows))
	seen := map[string]struct{}{}
	for _, repo := range rows {
		artifactRef := strings.TrimSpace(repo.ArtifactRef)
		if artifactRef == "" {
			continue
		}
		repo.Branch = strings.TrimSpace(repo.Branch)
		key := artifactBranchKey(artifactRef, repo.Branch)
		if _, exists := seen[key]; exists {
			continue
		}
		item := ArtifactListItem{
			ArtifactRef:          artifactRef,
			Branch:               repo.Branch,
			CurrentSnapshot:      repo.CurrentSnapshot,
			IngestSnapshot:       repo.IngestSnapshot,
			LatestTag:            repo.LatestTag,
			LatestRelease:        repo.LatestRelease,
			SourceURL:            repo.SourceURL,
			ArtifactSubpath:      repo.ArtifactSubpath,
			TargetCommit:         repo.TargetCommit,
			LastProcessedCommit:  repo.LastProcessedCommit,
			LastProcessedTag:     repo.LastProcessedTag,
			LastStructuralCommit: repo.LastStructuralCommit,
			ModuleVersion:        repo.ModuleVersion,
			GitDescribe:          repo.GitDescribe,
			UpdatePolicy:         repo.UpdatePolicy,
			EnrichmentMode:       repo.EnrichmentMode,
			EnrichmentStatus:     repo.EnrichmentStatus,
			SummaryAvailable:     repo.SummaryAvailable,
			ProcessedAt:          repo.ProcessedAt,
			Source:               "artifact.Metadata",
		}
		if strings.TrimSpace(repo.LLMCostSummary) != "" {
			summary, err := decodeStoredLLMCostSummary(repo.LLMCostSummary)
			if err != nil {
				return nil, fmt.Errorf("decode llm cost summary for %s: %w", artifactRef, err)
			}
			item.LLMCostSummary = summary
		}
		deduped = append(deduped, item)
		seen[key] = struct{}{}
	}
	return deduped, nil
}

// decodeProjectFallback parses a code.Project fallback query response into a
// deduplicated slice of ArtifactListItem. Only ArtifactRef, Branch, and
// Source="code.Project" are populated; all other fields remain zero. Handles
// both top-level and {"data":{"projects":[...]}} wrapped response shapes.
func decodeProjectFallback(raw []byte) ([]ArtifactListItem, error) {
	type projectRow struct {
		ArtifactRef string `json:"artifact_ref"`
		Branch      string `json:"branch"`
	}
	type payload struct {
		Projects []projectRow `json:"projects"`
		Data     struct {
			Projects []projectRow `json:"projects"`
		} `json:"data"`
		Errors []struct {
			Message string `json:"message"`
		} `json:"errors"`
	}
	var decoded payload
	if len(raw) == 0 {
		return nil, nil
	}
	if err := json.Unmarshal(raw, &decoded); err != nil {
		return nil, fmt.Errorf("decode project fallback list response: %w", err)
	}
	if len(decoded.Errors) > 0 {
		return nil, fmt.Errorf("project fallback list query error: %s", strings.TrimSpace(decoded.Errors[0].Message))
	}
	rows := decoded.Projects
	if len(rows) == 0 && len(decoded.Data.Projects) > 0 {
		rows = decoded.Data.Projects
	}
	repos := make([]ArtifactListItem, 0, len(rows))
	seen := map[string]struct{}{}
	for _, row := range rows {
		repoRef := strings.TrimSpace(row.ArtifactRef)
		if repoRef == "" {
			continue
		}
		branch := strings.TrimSpace(row.Branch)
		key := artifactBranchKey(repoRef, branch)
		if _, exists := seen[key]; exists {
			continue
		}
		repos = append(repos, ArtifactListItem{
			ArtifactRef: repoRef,
			Branch:      branch,
			Source:      "code.Project",
		})
		seen[key] = struct{}{}
	}
	return repos, nil
}

// queryMetadataRows loads artifact metadata rows for a caller-provided DQL
// query string and decodes them into ArtifactListItem records. Returns an
// error when storage is nil or when the storage query fails.
func queryMetadataRows(ctx context.Context, storage ports.StoragePort, query string) ([]ArtifactListItem, error) {
	if storage == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return nil, err
	}
	return decodeListMetadata(raw)
}

// ExecuteList returns a deterministic list of artifact refs present in the
// selected graph. It queries artifact.Metadata rows first; if the result is
// empty it falls back to code.Project rows (replacing, not merging). The
// returned slice is sorted by the 3-tuple (ArtifactRef, Branch, Source) and
// truncated to limit.
func ExecuteList(ctx context.Context, storage ports.StoragePort, limit int) ([]ArtifactListItem, error) {
	repos, err := queryMetadataRows(ctx, storage, BuildListMetadataQuery(limit))
	if err != nil {
		return nil, err
	}
	if len(repos) == 0 {
		projectsRaw, fallbackErr := storage.Query(ctx, BuildListProjectFallbackQuery(limit), nil)
		if fallbackErr != nil {
			return nil, fallbackErr
		}
		repos, err = decodeProjectFallback(projectsRaw)
		if err != nil {
			return nil, err
		}
	}
	sort.Slice(repos, func(i, j int) bool {
		if repos[i].ArtifactRef != repos[j].ArtifactRef {
			return repos[i].ArtifactRef < repos[j].ArtifactRef
		}
		if repos[i].Branch != repos[j].Branch {
			return repos[i].Branch < repos[j].Branch
		}
		return repos[i].Source < repos[j].Source
	})
	if len(repos) > limit {
		repos = append([]ArtifactListItem{}, repos[:limit]...)
	}
	return repos, nil
}
