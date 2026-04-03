// Package cli wires CLI commands to application services.
package cli

import (
	"encoding/json"
	"fmt"
	"regexp"
	"strconv"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// openVersionEnd is the sentinel used for open version ranges.
const openVersionEnd = int64(^uint64(0) >> 1)

const vectorSearchScopedOversampleFactor = 10

// queryNeeds captures enrichment requirements inferred from a DQL query.
type queryNeeds struct {
	Summary            bool // Summary reports whether summary text is required.
	SummaryEmbedding   bool // SummaryEmbedding reports whether summary embeddings are required.
	ContentEmbedding   bool // ContentEmbedding reports whether content embeddings are required.
	DocstringEmbedding bool // DocstringEmbedding reports whether docstring embeddings are required.
}

// requiresMetadata reports whether metadata is needed to validate the query.
func (q queryNeeds) requiresMetadata() bool {
	return q.Summary || q.SummaryEmbedding || q.ContentEmbedding || q.DocstringEmbedding
}

// detectQueryNeeds infers required enrichment data from a DQL query string.
func detectQueryNeeds(query string) queryNeeds {
	needs := queryNeeds{}
	if containsField(query, "summary") ||
		containsField(query, "summary_context_ids") ||
		containsField(query, "important_comments") ||
		containsField(query, "important_comment_types") ||
		containsField(query, "docstring_accuracy") ||
		containsField(query, "docstring_completeness") {
		needs.Summary = true
	}
	if containsField(query, "summary_embedding") {
		needs.SummaryEmbedding = true
		needs.Summary = true
	}
	if containsField(query, "content_embedding") {
		needs.ContentEmbedding = true
	}
	if containsField(query, "docstring_embedding") {
		needs.DocstringEmbedding = true
	}
	return needs
}

// containsField reports whether a field name appears in the DQL query.
func containsField(query string, field string) bool {
	re := regexp.MustCompile(`(?i)\b` + regexp.QuoteMeta(field) + `\b`)
	return re.MatchString(query)
}

// parseArtifactRef converts a artifact_ref string into a structured ArtifactRef.
func parseArtifactRef(value string) (core.ArtifactRef, error) {
	value = strings.TrimSpace(value)
	if value == "" {
		return core.ArtifactRef{}, fmt.Errorf("artifact_ref is empty")
	}
	parts := strings.SplitN(value, "@", 2)
	ref := core.ArtifactRef{ArtifactID: strings.TrimSpace(parts[0])}
	if ref.ArtifactID == "" {
		return core.ArtifactRef{}, fmt.Errorf("artifact_ref artifact_id is empty")
	}
	if len(parts) == 2 {
		ref.Branch = strings.TrimSpace(parts[1])
	}
	return ref, nil
}

// repoRefValue returns the canonical artifact_ref value used for storage filters.
func repoRefValue(ref core.ArtifactRef) string {
	return strings.TrimSpace(ref.String())
}

// repoBranchFilter returns a branch filter clause when branch is set.
func repoBranchFilter(ref core.ArtifactRef) string {
	branch := strings.TrimSpace(ref.Branch)
	if branch == "" {
		return ""
	}
	return fmt.Sprintf("eq(branch, %q)", branch)
}

// repoScopeFilter returns a repo+branch scope filter expression.
func repoScopeFilter(ref core.ArtifactRef) string {
	return joinFilterClauses(
		fmt.Sprintf("eq(artifact_ref, %q)", repoRefValue(ref)),
		repoBranchFilter(ref),
	)
}

// sourceScopeFilter returns a source_id filter clause when source_id is set.
func sourceScopeFilter(sourceID string) string {
	sourceID = strings.TrimSpace(sourceID)
	if sourceID == "" {
		return ""
	}
	return fmt.Sprintf("eq(source_id, %q)", sourceID)
}

// joinFilterClauses joins non-empty clauses with AND.
func joinFilterClauses(clauses ...string) string {
	clean := make([]string, 0, len(clauses))
	for _, clause := range clauses {
		clause = strings.TrimSpace(clause)
		if clause == "" {
			continue
		}
		clean = append(clean, clause)
	}
	return strings.Join(clean, " AND ")
}

// normalizeLimit resolves a default limit and enforces a hard cap.
func normalizeLimit(value int, defaultValue int, max int) (int, error) {
	limit := value
	if limit <= 0 {
		limit = defaultValue
	}
	if limit <= 0 {
		return 0, fmt.Errorf("limit must be positive")
	}
	if limit > max {
		return 0, fmt.Errorf("limit %d exceeds hard cap %d", limit, max)
	}
	return limit, nil
}

// normalizeDQLVars ensures DQL variables use the $-prefixed form.
func normalizeDQLVars(vars map[string]string) map[string]string {
	if len(vars) == 0 {
		return nil
	}
	normalized := make(map[string]string, len(vars))
	for key, value := range vars {
		key = strings.TrimSpace(key)
		if key == "" {
			continue
		}
		if !strings.HasPrefix(key, "$") {
			key = "$" + key
		}
		normalized[key] = value
	}
	if len(normalized) == 0 {
		return nil
	}
	return normalized
}

// latestVersionFilter returns a DQL filter expression for open snapshot_end nodes.
//
// Legacy rows may still only carry version_* intervals, so overview/search/traversal
// queries keep a compatibility fallback until the DB is fully rebuilt.
func latestVersionFilter() string {
	return fmt.Sprintf("(eq(snapshot_end, %d) OR (NOT has(snapshot_end) AND eq(version_end, %d)))", openVersionEnd, openVersionEnd)
}

// snapshotVersionFilter returns a DQL filter expression scoped to one active snapshot.
func snapshotVersionFilter(snapshot int64) string {
	if snapshot <= 0 {
		return latestVersionFilter()
	}
	return fmt.Sprintf("((le(snapshot_start, %d) AND ge(snapshot_end, %d)) OR (NOT has(snapshot_start) AND le(version_start, %d) AND ge(version_end, %d)))", snapshot, snapshot, snapshot, snapshot)
}

// rootNodeFilter returns the root-node lookup filter for scoped traversal tools.
func rootNodeFilter(repoRef core.ArtifactRef, snapshot int64) string {
	return joinFilterClauses(repoScopeFilter(repoRef), snapshotVersionFilter(snapshot))
}

// traversalFilter returns the edge-expansion filter for refs/nav helpers.
func traversalFilter(scope string, repoRef core.ArtifactRef, sourceID string, snapshot int64) string {
	switch normalizeTraversalScope(scope, traversalScopeArtifact) {
	case traversalScopeSource:
		filter := joinFilterClauses(sourceScopeFilter(sourceID), repoBranchFilter(repoRef), snapshotVersionFilter(snapshot))
		if strings.TrimSpace(filter) == "" {
			return rootNodeFilter(repoRef, snapshot)
		}
		return filter
	case traversalScopeGlobal:
		return snapshotVersionFilter(snapshot)
	default:
		return rootNodeFilter(repoRef, snapshot)
	}
}

// inboundPackageTraversalFilter returns the refs.find edge filter for reverse package lookups.
func inboundPackageTraversalFilter(scope string, repoRef core.ArtifactRef, sourceID string, snapshot int64) string {
	switch normalizeTraversalScope(scope, traversalScopeArtifact) {
	case traversalScopeSource:
		return joinFilterClauses(sourceScopeFilter(sourceID), repoBranchFilter(repoRef), snapshotVersionFilter(snapshot))
	case traversalScopeGlobal:
		return snapshotVersionFilter(snapshot)
	default:
		return joinFilterClauses(repoScopeFilter(repoRef), snapshotVersionFilter(snapshot))
	}
}

// findReferencesTraversalFilter returns the edge-expansion filter for refs.find queries.
func findReferencesTraversalFilter(edge string, inbound bool, scope string, repoRef core.ArtifactRef, sourceID string, snapshot int64) string {
	if inbound && edge == "code.depends_on_package" {
		return inboundPackageTraversalFilter(scope, repoRef, sourceID, snapshot)
	}
	return traversalFilter(scope, repoRef, sourceID, snapshot)
}

// navTraversalFilter returns the edge-expansion filter for graph navigation helpers.
func navTraversalFilter(scope string, repoRef core.ArtifactRef, sourceID string, snapshot int64) string {
	switch normalizeTraversalScope(scope, traversalScopeArtifact) {
	case traversalScopeSource:
		filter := joinFilterClauses(sourceScopeFilter(sourceID), repoBranchFilter(repoRef), snapshotVersionFilter(snapshot))
		if strings.TrimSpace(filter) == "" {
			return rootNodeFilter(repoRef, snapshot)
		}
		return filter
	case traversalScopeGlobal:
		return snapshotVersionFilter(snapshot)
	default:
		return rootNodeFilter(repoRef, snapshot)
	}
}

// buildRepoListMetadataQuery builds a DQL query listing artifact metadata rows.
func buildRepoListMetadataQuery(limit int) string {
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

// buildRepoListProjectFallbackQuery builds a DQL query listing latest project repo refs.
func buildRepoListProjectFallbackQuery(limit int) string {
	return fmt.Sprintf(`{
  projects(func: type(code.Project), first: %d) @filter(%s) {
    artifact_ref
    branch
  }
}`, limit, latestVersionFilter())
}

// buildRepoOverviewQuery builds a summary DQL query for a repo.
func buildRepoOverviewQuery(repoRef core.ArtifactRef, snapshot int64, limit int, includeSummary bool) string {
	fields := []string{"id", "artifact_ref", "branch", "docstring"}
	if includeSummary {
		fields = append(fields, "summary")
	}
	projectOverviewFieldsList := append(append([]string{}, fields...), "latest_commit", "version_start", "version_end", "version_semver_str", "version_timestamp", "snapshot_start", "snapshot_end")
	projectFields := strings.Join(projectOverviewFieldsList, "\n    ")
	projectSnapshotFields := strings.Join(projectOverviewFieldsList, "\n      ")
	packageFields := strings.Join(append(fields, "parent_id", "version_start", "version_end", "version_semver_str", "version_timestamp", "snapshot_start", "snapshot_end"), "\n    ")
	blockFields := strings.Join(append(fields, "file_path", "block_kind", "version_start", "version_end", "version_semver_str", "version_timestamp", "snapshot_start", "snapshot_end"), "\n    ")
	filter := joinFilterClauses(repoScopeFilter(repoRef), snapshotVersionFilter(snapshot))
	metadataFilter := joinFilterClauses("type(artifact.Metadata)", repoBranchFilter(repoRef))
	return fmt.Sprintf(`{
  metadata(func: eq(artifact_ref, %q)) @filter(%s) {
    source_id
    source_kind
    artifact_ref
    artifact_kind
    branch
    language
    current_snapshot
    snapshot_ledger
    ingest_snapshot
    ingest_snapshot_ledger
    snapshot_descriptors
    source_url
    artifact_subpath
    target_commit
    last_processed_commit
    last_processed_tag
    last_structural_commit
    last_embedding_commit
    last_enrichment_commit
    latest_tag
    latest_release
    module_version
    git_describe
    update_policy
    enrichment_mode
    summary_available
    embedding_mode
    enrichment_status
    enrichment_error
    enrichment_started_at
    enrichment_ended_at
    enrichment_models
    ingest_version
    schema_rev
    llm_cost_summary
    embedding_model
    processed_at
    project_snapshots: repo_project_snapshots (first: %d, orderdesc: version_timestamp) {
%s
    }
  }
  projects(func: type(code.Project), first: %d) @filter(%s) {
    %s
  }
  packages(func: type(code.Package), first: %d) @filter(%s) {
    %s
  }
  blocks(func: type(code.Block), first: %d) @filter(%s) {
    %s
  }
}`, repoRefValue(repoRef), metadataFilter, limit, indentForNestedField(projectSnapshotFields), limit, filter, projectFields, limit, filter, packageFields, limit, filter, blockFields)
}

// keywordSearchQuery builds a DQL query for keyword search.
func keywordSearchQuery(nodeType string, filter string, repoRef core.ArtifactRef, snapshot int64, limit int, includeSummary bool) string {
	typeFilter := ""
	if repoRef.ArtifactID != "" {
		typeFilter = fmt.Sprintf(" @filter(%s AND %s AND (%s))", repoScopeFilter(repoRef), snapshotVersionFilter(snapshot), filter)
	} else {
		typeFilter = fmt.Sprintf(" @filter(%s AND (%s))", latestVersionFilter(), filter)
	}
	summaryField := ""
	if includeSummary {
		summaryField = "\n    summary"
	}
	return fmt.Sprintf(`{
  results(func: type(%s), first: %d)%s {
    id
    artifact_ref
    branch
    parent_id
    file_path
    block_kind
    docstring
%s
  }
}`, nodeType, limit, typeFilter, summaryField)
}

// buildKeywordFilter constructs an anyofterms OR filter across fields.
func buildKeywordFilter(fields []string, query string) (string, error) {
	query = strings.TrimSpace(query)
	if query == "" {
		return "", fmt.Errorf("query is empty")
	}
	if len(fields) == 0 {
		return "", fmt.Errorf("fields are empty")
	}
	quoted := strconv.Quote(query)
	clauses := make([]string, 0, len(fields))
	for _, field := range fields {
		field = strings.TrimSpace(field)
		if field == "" {
			continue
		}
		clauses = append(clauses, fmt.Sprintf("anyofterms(%s, %s)", field, quoted))
	}
	if len(clauses) == 0 {
		return "", fmt.Errorf("fields are empty")
	}
	return strings.Join(clauses, " OR "), nil
}

// buildVectorSearchQuery builds a full DQL query for vector similarity.
func buildVectorSearchQuery(nodeType string, predicate string, repoRef core.ArtifactRef, snapshot int64, limit int, vector []float32) (string, error) {
	root, err := buildVectorSearchRoot("results", nodeType, predicate, repoRef, snapshot, limit, vector)
	if err != nil {
		return "", err
	}
	return fmt.Sprintf("{\n  %s\n}", root), nil
}

// buildVectorSearchRoot builds a single root block for vector similarity.
func buildVectorSearchRoot(rootName string, nodeType string, predicate string, repoRef core.ArtifactRef, snapshot int64, limit int, vector []float32) (string, error) {
	if len(vector) == 0 {
		return "", fmt.Errorf("vector is empty")
	}
	nodeType = strings.TrimSpace(nodeType)
	if nodeType == "" {
		return "", fmt.Errorf("node type is empty")
	}
	raw, err := json.Marshal(vector)
	if err != nil {
		return "", fmt.Errorf("marshal vector: %w", err)
	}
	vectorLiteral := fmt.Sprintf("\"%s\"", string(raw))
	typeFilter := fmt.Sprintf("type(%s)", nodeType)
	filter := ""
	candidateLimit := limit
	if repoRef.ArtifactID != "" {
		candidateLimit = vectorSearchCandidateLimit(limit, true)
		filter = fmt.Sprintf(" @filter(%s AND %s AND %s)", typeFilter, repoScopeFilter(repoRef), snapshotVersionFilter(snapshot))
	} else {
		filter = fmt.Sprintf(" @filter(%s AND %s)", typeFilter, latestVersionFilter())
	}
	return fmt.Sprintf(`%s(func: similar_to(%s, %d, %s))%s {
    id
    artifact_ref
    branch
    parent_id
    file_path
    block_kind
    docstring
    summary
  }`, rootName, predicate, candidateLimit, vectorLiteral, filter), nil
}

// vectorSearchCandidateLimit expands ANN candidate counts when artifact scoping is applied.
func vectorSearchCandidateLimit(limit int, scoped bool) int {
	if limit <= 0 {
		return limit
	}
	if !scoped {
		return limit
	}
	return limit * vectorSearchScopedOversampleFactor
}

// buildFindReferencesQuery builds a DQL query to find references.
func buildFindReferencesQuery(edge string, inbound bool, repoRef core.ArtifactRef, sourceID string, snapshot int64, scope string, nodeID string, limit int) string {
	target := edge
	if inbound {
		target = "~" + edge
	}
	rootFilter := rootNodeFilter(repoRef, snapshot)
	edgeFilter := findReferencesTraversalFilter(edge, inbound, scope, repoRef, sourceID, snapshot)
	filterDirective := ""
	if strings.TrimSpace(edgeFilter) != "" {
		filterDirective = fmt.Sprintf(" @filter(%s)", edgeFilter)
	}
	return fmt.Sprintf(`{
  root(func: eq(id, %q), first: 1) @filter(%s) {
    id
    artifact_ref
    branch
    refs: %s (first: %d)%s {
      id
      artifact_ref
      branch
      source_id
      parent_id
      file_path
      block_kind
    }
  }
}`, nodeID, rootFilter, target, limit, filterDirective)
}

// buildGraphNavQuery builds a DQL recurse query for graph navigation.
func buildGraphNavQuery(edge string, inbound bool, repoRef core.ArtifactRef, sourceID string, snapshot int64, scope string, nodeID string, limit int, depth int) string {
	target := edge
	if inbound {
		target = "~" + edge
	}
	rootFilter := rootNodeFilter(repoRef, snapshot)
	edgeFilter := navTraversalFilter(scope, repoRef, sourceID, snapshot)
	target = fmt.Sprintf("%s @filter(%s)", target, edgeFilter)
	recurseDepth := depth + 1
	if depth < 1 {
		recurseDepth = 1
	}
	return fmt.Sprintf(`{
  nav(func: eq(id, %q), first: %d) @filter(%s) @recurse(depth: %d, loop: false) {
    id
    artifact_ref
    branch
    source_id
    parent_id
    file_path
    block_kind
    %s
  }
}`, nodeID, limit, rootFilter, recurseDepth, target)
}

// buildNodeFullQuery builds a DQL query that expands a node and reverse edges.
func buildNodeFullQuery(repoRef core.ArtifactRef, sourceID string, snapshot int64, scope string, nodeID string, limit int) string {
	rootFilter := rootNodeFilter(repoRef, snapshot)
	edgeFilter := traversalFilter(scope, repoRef, sourceID, snapshot)
	return fmt.Sprintf(`{
  node(func: eq(id, %q), first: 1) @filter(%s) {
    expand(_all_)
    defines_value_of: code.defines_value_of (first: %d) @filter(%s) { id artifact_ref branch source_id parent_id file_path block_kind }
    callers: ~code.depends_on (first: %d) @filter(%s) { id artifact_ref branch source_id parent_id file_path block_kind }
    callers_pkg: ~code.depends_on_package (first: %d) @filter(%s) { id artifact_ref branch source_id parent_id }
    contains: ~code.contains (first: %d) @filter(%s) { id artifact_ref branch source_id parent_id file_path block_kind }
  }
  llm_calls(func: eq(target_ids, %q), first: %d) @filter(eq(artifact_ref, %q)) {
    call_key
    llm_operation
    model_reported
    estimated_cost_usd
    provider_reported_cost_usd
    recorded_at
    target_node_type
    target_ids
  }
}`, nodeID, rootFilter, limit, edgeFilter, limit, edgeFilter, limit, edgeFilter, limit, edgeFilter, nodeID, max(limit*4, 25), repoRefValue(repoRef))
}

// indentForNestedField shifts one block of DQL fields for nested object selection.
func indentForNestedField(value string) string {
	value = strings.TrimSpace(value)
	if value == "" {
		return ""
	}
	lines := strings.Split(value, "\n")
	for idx, line := range lines {
		lines[idx] = "      " + strings.TrimSpace(line)
	}
	return strings.Join(lines, "\n")
}
