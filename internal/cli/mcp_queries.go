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

// parseRepoRef converts a repo_ref string into a structured RepoRef.
func parseRepoRef(value string) (core.RepoRef, error) {
	value = strings.TrimSpace(value)
	if value == "" {
		return core.RepoRef{}, fmt.Errorf("repo_ref is empty")
	}
	parts := strings.SplitN(value, "@", 2)
	ref := core.RepoRef{RepoID: strings.TrimSpace(parts[0])}
	if ref.RepoID == "" {
		return core.RepoRef{}, fmt.Errorf("repo_ref repo_id is empty")
	}
	if len(parts) == 2 {
		ref.Branch = strings.TrimSpace(parts[1])
	}
	return ref, nil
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

// buildRepoOverviewQuery builds a summary DQL query for a repo.
func buildRepoOverviewQuery(repoRef core.RepoRef, limit int, includeSummary bool) string {
	fields := []string{"id", "repo_ref", "docstring"}
	if includeSummary {
		fields = append(fields, "summary")
	}
	projectFields := strings.Join(fields, "\n    ")
	packageFields := strings.Join(append(fields, "parent_id"), "\n    ")
	blockFields := strings.Join(append(fields, "file_path", "block_kind"), "\n    ")
	return fmt.Sprintf(`{
  metadata(func: eq(repo_ref, %q)) @filter(type(repo.Metadata)) {
    repo_ref
    current_snapshot
    enrichment_mode
    summary_available
    embedding_mode
    enrichment_models
    embedding_model
    processed_at
  }
  projects(func: type(code.Project), first: %d) @filter(eq(repo_ref, %q)) {
    %s
  }
  packages(func: type(code.Package), first: %d) @filter(eq(repo_ref, %q)) {
    %s
  }
  blocks(func: type(code.Block), first: %d) @filter(eq(repo_ref, %q)) {
    %s
  }
}`, repoRef.String(), limit, repoRef.String(), projectFields, limit, repoRef.String(), packageFields, limit, repoRef.String(), blockFields)
}

// keywordSearchQuery builds a DQL query for keyword search.
func keywordSearchQuery(nodeType string, filter string, repoRef core.RepoRef, limit int) string {
	typeFilter := ""
	if repoRef.RepoID != "" {
		typeFilter = fmt.Sprintf(" @filter(eq(repo_ref, %q) AND (%s))", repoRef.String(), filter)
	} else {
		typeFilter = fmt.Sprintf(" @filter(%s)", filter)
	}
	return fmt.Sprintf(`{
  results(func: type(%s), first: %d)%s {
    id
    repo_ref
    parent_id
    file_path
    block_kind
    docstring
    summary
  }
}`, nodeType, limit, typeFilter)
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
func buildVectorSearchQuery(nodeType string, predicate string, repoRef core.RepoRef, limit int, vector []float32) (string, error) {
	root, err := buildVectorSearchRoot("results", nodeType, predicate, repoRef, limit, vector)
	if err != nil {
		return "", err
	}
	return fmt.Sprintf("{\n  %s\n}", root), nil
}

// buildVectorSearchRoot builds a single root block for vector similarity.
func buildVectorSearchRoot(rootName string, nodeType string, predicate string, repoRef core.RepoRef, limit int, vector []float32) (string, error) {
	if len(vector) == 0 {
		return "", fmt.Errorf("vector is empty")
	}
	raw, err := json.Marshal(vector)
	if err != nil {
		return "", fmt.Errorf("marshal vector: %w", err)
	}
	vectorLiteral := fmt.Sprintf("\"%s\"", string(raw))
	filter := ""
	if repoRef.RepoID != "" {
		filter = fmt.Sprintf(" @filter(eq(repo_ref, %q))", repoRef.String())
	}
	return fmt.Sprintf(`%s(func: similar_to(%s, %d, %s))%s {
    id
    repo_ref
    parent_id
    file_path
    block_kind
    docstring
    summary
  }`, rootName, predicate, limit, vectorLiteral, filter), nil
}

// buildFindReferencesQuery builds a DQL query to find references.
func buildFindReferencesQuery(edge string, inbound bool, repoRef core.RepoRef, nodeID string, limit int) string {
	target := edge
	if inbound {
		target = "~" + edge
	}
	return fmt.Sprintf(`{
  root(func: eq(id, %q), first: 1) @filter(eq(repo_ref, %q)) {
    id
    repo_ref
    refs: %s (first: %d) @filter(eq(repo_ref, %q)) {
      id
      repo_ref
      parent_id
      file_path
      block_kind
    }
  }
}`, nodeID, repoRef.String(), target, limit, repoRef.String())
}

// buildGraphNavQuery builds a DQL recurse query for graph navigation.
func buildGraphNavQuery(edge string, inbound bool, repoRef core.RepoRef, nodeID string, limit int, depth int) string {
	target := edge
	if inbound {
		target = "~" + edge
	}
	return fmt.Sprintf(`{
  nav(func: eq(id, %q), first: %d) @filter(eq(repo_ref, %q)) @recurse(depth: %d, loop: false) {
    id
    repo_ref
    parent_id
    file_path
    block_kind
    %s
  }
}`, nodeID, limit, repoRef.String(), depth, target)
}

// buildNodeFullQuery builds a DQL query that expands a node and reverse edges.
func buildNodeFullQuery(repoRef core.RepoRef, nodeID string, limit int) string {
	return fmt.Sprintf(`{
  node(func: eq(id, %q), first: 1) @filter(eq(repo_ref, %q)) {
    expand(_all_)
    callers: ~code.depends_on (first: %d) { id repo_ref parent_id file_path block_kind }
    callers_pkg: ~code.depends_on_package (first: %d) { id repo_ref parent_id }
    contains: ~code.contains (first: %d) { id repo_ref parent_id file_path block_kind }
  }
}`, nodeID, repoRef.String(), limit, limit, limit)
}
