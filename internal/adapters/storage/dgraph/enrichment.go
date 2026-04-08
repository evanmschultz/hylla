// Package dgraph provides Dgraph-specific storage adapters.
package dgraph

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

const (
	// enrichmentBlockInputBatchSize caps one Dgraph block-input query to avoid oversized gRPC responses on large repos.
	enrichmentBlockInputBatchSize = 32
	// enrichmentContainerInputBatchSize caps package/project input queries while keeping query overhead reasonable.
	enrichmentContainerInputBatchSize = 128
)

// WriteEnrichment persists enrichment updates for code nodes.
func (s *Storage) WriteEnrichment(ctx context.Context, updates []core.EnrichmentUpdate) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	if len(updates) == 0 {
		return nil
	}
	byType := make(map[core.EnrichmentNodeType][]core.EnrichmentUpdate)
	for _, update := range updates {
		byType[update.NodeType] = append(byType[update.NodeType], update)
	}
	builder := &strings.Builder{}
	deleteBuilder := &strings.Builder{}
	for nodeType, group := range byType {
		typeName, err := dgraphTypeForNode(nodeType)
		if err != nil {
			return err
		}
		uids, err := s.lookupUIDs(ctx, group, typeName)
		if err != nil {
			return err
		}
		for _, update := range group {
			uid := uids[update.ID]
			if uid == "" {
				continue
			}
			subject := uidSubject(uid)
			writeString(builder, subject, "summary", update.Summary)
			if err := writeVector(builder, subject, "summary_embedding", update.SummaryEmbedding); err != nil {
				return err
			}
			if err := writeVector(builder, subject, "content_embedding", update.ContentEmbedding); err != nil {
				return err
			}
			if err := writeVector(builder, subject, "docstring_embedding", update.DocstringEmbedding); err != nil {
				return err
			}
			writeString(builder, subject, "docstring_accuracy", string(update.DocstringAccuracy))
			writeString(builder, subject, "docstring_completeness", string(update.DocstringCompleteness))
			if len(update.ImportantComments) > 0 {
				if err := writeJSON(builder, subject, "important_comments", update.ImportantComments); err != nil {
					return err
				}
			}
			if len(update.ImportantCommentTypes) > 0 {
				writeStrings(builder, subject, "important_comment_types", update.ImportantCommentTypes)
			}
			if err := writeJSON(builder, subject, "enrichment_model", update.EnrichmentModel); err != nil {
				return err
			}
			writeString(builder, subject, "enrichment_run_id", update.EnrichmentRunID)
			writeBool(builder, subject, "enriched", update.Enriched)
			writeTime(builder, subject, "enriched_at", update.EnrichedAt)
			writeDeletePredicate(deleteBuilder, subject, "summary_context_ids")
			writeDeletePredicate(deleteBuilder, subject, "docstring_embedding")
			writeDeletePredicate(deleteBuilder, subject, "important_comments")
			writeDeletePredicate(deleteBuilder, subject, "important_comment_types")
			if len(update.SummaryContextIDs) > 0 {
				writeStrings(builder, subject, "summary_context_ids", update.SummaryContextIDs)
			}
		}
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	deleteNQuads := strings.TrimSpace(deleteBuilder.String())
	if deleteNQuads != "" {
		if err := client.DeleteNQuads(ctx, deleteNQuads); err != nil {
			return fmt.Errorf("clear summary_context_ids: %w", err)
		}
	}
	nquads := strings.TrimSpace(builder.String())
	if nquads == "" {
		return nil
	}
	if err := client.MutateNQuads(ctx, nquads); err != nil {
		return fmt.Errorf("write enrichment: %w", err)
	}
	return nil
}

// LoadBlockEnrichmentInputs returns enrichment inputs for block IDs at the snapshot.
func (s *Storage) LoadBlockEnrichmentInputs(ctx context.Context, repoRef core.ArtifactRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	if len(ids) == 0 {
		return map[string]core.EnrichmentInput{}, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	return loadEnrichmentInputsChunked(ids, enrichmentBlockInputBatchSize, func(chunkIDs []string) (map[string]core.EnrichmentInput, error) {
		query := buildEnrichmentQuery(repoRef, chunkIDs, snapshot, "code.Block", []string{
			"id",
			"block_kind",
			"parent_id",
			"contains_ids",
			`code.contains { id }`,
			"summary_context_ids",
			"summary_child_context_ids",
			"summary_dep_project_ids",
			"summary_dep_stdlib_ids",
			"summary_dep_third_party_ids",
			"receiver_type_id",
			"scc_id",
			"level",
			"go_version",
			"content",
			"docstring",
			"external_docs",
			"deps_project",
			"deps_third_party_versions",
			"deps_stdlib_versions",
			"dependency_relations_stdlib",
			"dependency_relations_third_party",
		})
		raw, err := client.Query(ctx, query)
		if err != nil {
			return nil, fmt.Errorf("load block inputs: %w", err)
		}
		return decodeBlockInputs(raw, snapshot, nil)
	})
}

// LoadPackageEnrichmentInputs returns enrichment inputs for package IDs at the snapshot.
func (s *Storage) LoadPackageEnrichmentInputs(ctx context.Context, repoRef core.ArtifactRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	if len(ids) == 0 {
		return map[string]core.EnrichmentInput{}, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	return loadEnrichmentInputsChunked(ids, enrichmentContainerInputBatchSize, func(chunkIDs []string) (map[string]core.EnrichmentInput, error) {
		query := buildEnrichmentQuery(repoRef, chunkIDs, snapshot, "code.Package", []string{
			"id",
			"parent_id",
			"contains_ids",
			`code.contains { id }`,
			"summary_context_ids",
			"summary_child_context_ids",
			"summary_dep_package_ids",
			"go_version",
			"docstring",
			"deps_package",
			"deps_package_versions",
		})
		raw, err := client.Query(ctx, query)
		if err != nil {
			return nil, fmt.Errorf("load package inputs: %w", err)
		}
		return decodeContainerInputs(raw, snapshot, core.EnrichmentNodePackage, nil)
	})
}

// LoadProjectEnrichmentInputs returns enrichment inputs for project IDs at the snapshot.
func (s *Storage) LoadProjectEnrichmentInputs(ctx context.Context, repoRef core.ArtifactRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	if len(ids) == 0 {
		return map[string]core.EnrichmentInput{}, nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	return loadEnrichmentInputsChunked(ids, enrichmentContainerInputBatchSize, func(chunkIDs []string) (map[string]core.EnrichmentInput, error) {
		query := buildEnrichmentQuery(repoRef, chunkIDs, snapshot, "code.Project", []string{
			"id",
			"contains_ids",
			`code.contains { id }`,
			"summary_context_ids",
			"summary_child_context_ids",
			"summary_dep_package_ids",
			"go_version",
			"docstring",
			"deps_package",
			"deps_package_versions",
		})
		raw, err := client.Query(ctx, query)
		if err != nil {
			return nil, fmt.Errorf("load project inputs: %w", err)
		}
		return decodeContainerInputs(raw, snapshot, core.EnrichmentNodeProject, nil)
	})
}

// LookupEnrichmentSnapshots returns prior enrichment data for the IDs at the snapshot.
func (s *Storage) LookupEnrichmentSnapshots(ctx context.Context, repoRef core.ArtifactRef, ids []string, snapshot int64, nodeType core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error) {
	if s == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	if len(ids) == 0 {
		return map[string]core.EnrichmentSnapshot{}, nil
	}
	typeName, err := dgraphTypeForNode(nodeType)
	if err != nil {
		return nil, err
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	return loadEnrichmentInputsChunked(ids, enrichmentBlockInputBatchSize, func(chunkIDs []string) (map[string]core.EnrichmentSnapshot, error) {
		query := buildEnrichmentQuery(repoRef, chunkIDs, snapshot, typeName, []string{
			"id",
			"summary",
			"summary_embedding",
			"content_embedding",
			"docstring_embedding",
			"summary_context_ids",
			"docstring_accuracy",
			"docstring_completeness",
			"important_comments",
			"important_comment_types",
			"enriched",
			"enriched_at",
			"enrichment_model",
			"enrichment_run_id",
		})
		raw, err := client.Query(ctx, query)
		if err != nil {
			return nil, fmt.Errorf("lookup enrichment snapshots: %w", err)
		}
		return decodeSnapshots(raw)
	})
}

// dgraphTypeForNode maps node types to Dgraph types.
func dgraphTypeForNode(nodeType core.EnrichmentNodeType) (string, error) {
	switch nodeType {
	case core.EnrichmentNodeBlock:
		return "code.Block", nil
	case core.EnrichmentNodePackage:
		return "code.Package", nil
	case core.EnrichmentNodeProject:
		return "code.Project", nil
	default:
		return "", fmt.Errorf("unknown node type: %s", nodeType)
	}
}

// buildEnrichmentQuery builds a filtered DQL query for enrichment nodes.
func buildEnrichmentQuery(repoRef core.ArtifactRef, ids []string, snapshot int64, typeName string, fields []string) string {
	filter := []string{
		fmt.Sprintf("type(%s)", typeName),
		artifactBranchFilter(repoRef),
	}
	if snapshot != 0 {
		filter = append(filter, snapshotAtFilter(snapshot))
	}
	if len(ids) > 0 {
		parts := make([]string, 0, len(ids))
		for _, id := range ids {
			if strings.TrimSpace(id) == "" {
				continue
			}
			parts = append(parts, fmt.Sprintf("eq(id, %q)", id))
		}
		if len(parts) > 0 {
			filter = append(filter, fmt.Sprintf("(%s)", strings.Join(parts, " OR ")))
		}
	}
	return fmt.Sprintf(`{
  nodes(func: eq(artifact_ref, %q)) @filter(%s) {
    %s
  }
}`, artifactRefValue(repoRef), joinFilterClauses(filter...), strings.Join(fields, "\n    "))
}

// loadEnrichmentInputsChunked merges per-chunk loader results into one map.
func loadEnrichmentInputsChunked[T any](ids []string, batchSize int, loader func([]string) (map[string]T, error)) (map[string]T, error) {
	cleanIDs := uniqueStrings(sanitizeIDs(ids))
	if len(cleanIDs) == 0 {
		return map[string]T{}, nil
	}
	if batchSize <= 0 || batchSize > len(cleanIDs) {
		batchSize = len(cleanIDs)
	}
	merged := make(map[string]T, len(cleanIDs))
	for _, chunkIDs := range chunkStrings(cleanIDs, batchSize) {
		chunk, err := loader(chunkIDs)
		if err != nil {
			return nil, err
		}
		for id, value := range chunk {
			merged[id] = value
		}
	}
	return merged, nil
}

// decodeBlockInputs converts Dgraph JSON into enrichment inputs for blocks.
func decodeBlockInputs(raw []byte, snapshot int64, childIDs map[string][]string) (map[string]core.EnrichmentInput, error) {
	var result struct {
		Nodes []struct {
			ID                      string   `json:"id"`
			BlockKind               string   `json:"block_kind"`
			ParentID                string   `json:"parent_id"`
			ContainsIDs             []string `json:"contains_ids"`
			SummaryContextIDs       []string `json:"summary_context_ids"`
			SummaryChildContextIDs  []string `json:"summary_child_context_ids"`
			SummaryDepProjectIDs    []string `json:"summary_dep_project_ids"`
			SummaryDepStdlibIDs     []string `json:"summary_dep_stdlib_ids"`
			SummaryDepThirdPartyIDs []string `json:"summary_dep_third_party_ids"`
			Children                []struct {
				ID string `json:"id"`
			} `json:"code.contains"`
			ReceiverTypeID            string   `json:"receiver_type_id"`
			SCCID                     string   `json:"scc_id"`
			Level                     int      `json:"level"`
			GoVersion                 string   `json:"go_version"`
			Content                   string   `json:"content"`
			Docstring                 string   `json:"docstring"`
			ExternalDocs              string   `json:"external_docs"`
			DepsProject               []string `json:"deps_project"`
			DepsThirdPartyVersions    string   `json:"deps_third_party_versions"`
			DepsStdlibVersions        string   `json:"deps_stdlib_versions"`
			DependencyRelationsStdlib string   `json:"dependency_relations_stdlib"`
			DependencyRelationsThird  string   `json:"dependency_relations_third_party"`
		} `json:"nodes"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("parse block inputs: %w", err)
	}
	output := make(map[string]core.EnrichmentInput)
	for _, node := range result.Nodes {
		docs := make(map[string]string)
		if strings.TrimSpace(node.ExternalDocs) != "" {
			if err := json.Unmarshal([]byte(node.ExternalDocs), &docs); err != nil {
				return nil, fmt.Errorf("parse external docs: %w", err)
			}
		}
		stdlibDeps, err := parseDependencyRelationKeys(node.DependencyRelationsStdlib)
		if err != nil {
			return nil, fmt.Errorf("parse stdlib deps: %w", err)
		}
		stdlibVersions, err := parseStringMap(node.DepsStdlibVersions)
		if err != nil {
			return nil, fmt.Errorf("parse stdlib version context: %w", err)
		}
		thirdPartyDeps, err := parseDependencyRelationKeys(node.DependencyRelationsThird)
		if err != nil {
			return nil, fmt.Errorf("parse third-party deps: %w", err)
		}
		thirdPartyVersions, err := parseStringMap(node.DepsThirdPartyVersions)
		if err != nil {
			return nil, fmt.Errorf("parse third-party version context: %w", err)
		}
		goVersion := strings.TrimSpace(node.GoVersion)
		if goVersion == "" {
			goVersion = firstStringMapValue(stdlibVersions)
		}
		output[node.ID] = core.EnrichmentInput{
			ID:                      node.ID,
			NodeType:                core.EnrichmentNodeBlock,
			BlockKind:               core.BlockKind(node.BlockKind),
			ParentID:                node.ParentID,
			ReceiverTypeID:          node.ReceiverTypeID,
			VersionStart:            snapshot,
			SCCID:                   node.SCCID,
			Level:                   node.Level,
			GoVersion:               goVersion,
			Content:                 node.Content,
			Docstring:               node.Docstring,
			ExternalDocs:            docs,
			DepsProject:             node.DepsProject,
			DepsStdlib:              stdlibDeps,
			DepsThirdParty:          thirdPartyDeps,
			DepsThirdPartyVersions:  thirdPartyVersions,
			ChildIDs:                logicalChildIDs(node.ContainsIDs, mergeLogicalFallbackIDs(childIDs[node.ID], enrichmentEdgeIDs(node.Children))),
			SummaryContextIDs:       uniqueStrings(node.SummaryContextIDs),
			SummaryChildContextIDs:  uniqueStrings(node.SummaryChildContextIDs),
			SummaryDepProjectIDs:    uniqueStrings(node.SummaryDepProjectIDs),
			SummaryDepStdlibIDs:     uniqueStrings(node.SummaryDepStdlibIDs),
			SummaryDepThirdPartyIDs: uniqueStrings(node.SummaryDepThirdPartyIDs),
		}
	}
	return output, nil
}

// parseDependencyRelationKeys extracts sorted dependency import paths from a relation map.
func parseDependencyRelationKeys(raw string) ([]string, error) {
	if strings.TrimSpace(raw) == "" {
		return nil, nil
	}
	relations := make(map[string][]core.DependencyRelation)
	if err := json.Unmarshal([]byte(raw), &relations); err != nil {
		return nil, err
	}
	keys := make([]string, 0, len(relations))
	for key := range relations {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys, nil
}

// parseStringMap decodes one stored JSON string map.
func parseStringMap(raw string) (map[string]string, error) {
	if strings.TrimSpace(raw) == "" {
		return nil, nil
	}
	values := make(map[string]string)
	if err := json.Unmarshal([]byte(raw), &values); err != nil {
		return nil, err
	}
	if len(values) == 0 {
		return nil, nil
	}
	return values, nil
}

// firstStringMapValue returns the first stable value from a string map.
func firstStringMapValue(values map[string]string) string {
	if len(values) == 0 {
		return ""
	}
	keys := make([]string, 0, len(values))
	for key := range values {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	for _, key := range keys {
		if value := strings.TrimSpace(values[key]); value != "" {
			return value
		}
	}
	return ""
}

// decodeContainerInputs converts Dgraph JSON into enrichment inputs for packages/projects.
func decodeContainerInputs(raw []byte, snapshot int64, nodeType core.EnrichmentNodeType, childIDs map[string][]string) (map[string]core.EnrichmentInput, error) {
	var result struct {
		Nodes []struct {
			ID                     string   `json:"id"`
			ParentID               string   `json:"parent_id"`
			ContainsIDs            []string `json:"contains_ids"`
			SummaryContextIDs      []string `json:"summary_context_ids"`
			SummaryChildContextIDs []string `json:"summary_child_context_ids"`
			SummaryDepPackageIDs   []string `json:"summary_dep_package_ids"`
			Children               []struct {
				ID string `json:"id"`
			} `json:"code.contains"`
			GoVersion           string   `json:"go_version"`
			Docstring           string   `json:"docstring"`
			DepsPackage         []string `json:"deps_package"`
			DepsPackageVersions string   `json:"deps_package_versions"`
		} `json:"nodes"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("parse container inputs: %w", err)
	}
	output := make(map[string]core.EnrichmentInput)
	for _, node := range result.Nodes {
		packageVersions, err := parseStringMap(node.DepsPackageVersions)
		if err != nil {
			return nil, fmt.Errorf("parse package version context: %w", err)
		}
		output[node.ID] = core.EnrichmentInput{
			ID:                     node.ID,
			NodeType:               nodeType,
			ParentID:               node.ParentID,
			GoVersion:              strings.TrimSpace(node.GoVersion),
			Docstring:              node.Docstring,
			VersionStart:           snapshot,
			ChildIDs:               logicalChildIDs(node.ContainsIDs, mergeLogicalFallbackIDs(childIDs[node.ID], enrichmentEdgeIDs(node.Children))),
			SummaryContextIDs:      uniqueStrings(node.SummaryContextIDs),
			SummaryChildContextIDs: uniqueStrings(node.SummaryChildContextIDs),
			SummaryDepPackageIDs:   uniqueStrings(node.SummaryDepPackageIDs),
			DepsPackage:            append([]string(nil), node.DepsPackage...),
			DepsPackageVersions:    packageVersions,
		}
	}
	return output, nil
}

// logicalChildIDs prefers source-owned contains IDs and falls back to legacy decoded child maps when necessary.
func logicalChildIDs(containsIDs []string, fallback []string) []string {
	if len(containsIDs) > 0 {
		return uniqueStrings(containsIDs)
	}
	return uniqueStrings(fallback)
}

// enrichmentEdgeIDs extracts stable logical IDs from legacy code.contains edge payloads.
func enrichmentEdgeIDs(edges []struct {
	ID string `json:"id"`
},
) []string {
	if len(edges) == 0 {
		return nil
	}
	ids := make([]string, 0, len(edges))
	for _, edge := range edges {
		if id := strings.TrimSpace(edge.ID); id != "" {
			ids = append(ids, id)
		}
	}
	return uniqueStrings(ids)
}

// mergeLogicalFallbackIDs merges any decoded fallback child ID sources before logicalChildIDs chooses between scalars and fallback.
func mergeLogicalFallbackIDs(groups ...[]string) []string {
	merged := make([]string, 0)
	for _, group := range groups {
		merged = append(merged, group...)
	}
	return uniqueStrings(merged)
}

// decodeSnapshots converts Dgraph JSON into enrichment snapshots.
func decodeSnapshots(raw []byte) (map[string]core.EnrichmentSnapshot, error) {
	var result struct {
		Nodes []struct {
			ID                    string    `json:"id"`
			Summary               string    `json:"summary"`
			SummaryEmbedding      []float64 `json:"summary_embedding"`
			ContentEmbedding      []float64 `json:"content_embedding"`
			DocstringEmbedding    []float64 `json:"docstring_embedding"`
			SummaryContext        []string  `json:"summary_context_ids"`
			DocstringAccuracy     string    `json:"docstring_accuracy"`
			DocstringCompleteness string    `json:"docstring_completeness"`
			ImportantComments     string    `json:"important_comments"`
			ImportantCommentTypes []string  `json:"important_comment_types"`
			Enriched              bool      `json:"enriched"`
			EnrichedAt            string    `json:"enriched_at"`
			EnrichmentModel       string    `json:"enrichment_model"`
			EnrichmentRunID       string    `json:"enrichment_run_id"`
		} `json:"nodes"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("parse snapshots: %w", err)
	}
	output := make(map[string]core.EnrichmentSnapshot)
	for _, node := range result.Nodes {
		enrichedAt, _ := time.Parse(time.RFC3339Nano, node.EnrichedAt)
		var comments []core.ImportantComment
		if strings.TrimSpace(node.ImportantComments) != "" {
			if err := json.Unmarshal([]byte(node.ImportantComments), &comments); err != nil {
				return nil, fmt.Errorf("parse important comments: %w", err)
			}
		}
		output[node.ID] = core.EnrichmentSnapshot{
			ID:                    node.ID,
			Summary:               node.Summary,
			SummaryEmbedding:      float64To32(node.SummaryEmbedding),
			ContentEmbedding:      float64To32(node.ContentEmbedding),
			DocstringEmbedding:    float64To32(node.DocstringEmbedding),
			SummaryContextIDs:     node.SummaryContext,
			DocstringAccuracy:     core.DocstringAccuracy(node.DocstringAccuracy),
			DocstringCompleteness: core.DocstringCompleteness(node.DocstringCompleteness),
			ImportantComments:     comments,
			ImportantCommentTypes: node.ImportantCommentTypes,
			Enriched:              node.Enriched,
			EnrichedAt:            enrichedAt,
			EnrichmentModel:       node.EnrichmentModel,
			EnrichmentRunID:       node.EnrichmentRunID,
		}
	}
	return output, nil
}

// lookupUIDs resolves Dgraph UIDs for updates.
func (s *Storage) lookupUIDs(ctx context.Context, updates []core.EnrichmentUpdate, typeName string) (map[string]string, error) {
	if len(updates) == 0 {
		return map[string]string{}, nil
	}
	ids := make([]string, 0, len(updates))
	var (
		repoRef  core.ArtifactRef
		snapshot int64
	)
	for _, update := range updates {
		if repoRef.ArtifactID == "" {
			repoRef = update.ArtifactRef
		}
		if snapshot == 0 {
			snapshot = update.VersionStart
		}
		if update.ID != "" {
			ids = append(ids, update.ID)
		}
	}
	if repoRef.ArtifactID == "" || snapshot == 0 || len(ids) == 0 {
		return map[string]string{}, nil
	}
	query := buildUIDQuery(repoRef, ids, snapshot, typeName)
	client, err := s.getClient(ctx)
	if err != nil {
		return nil, err
	}
	raw, err := client.Query(ctx, query)
	if err != nil {
		return nil, fmt.Errorf("lookup uids: %w", err)
	}
	var result struct {
		Nodes []struct {
			ID  string `json:"id"`
			UID string `json:"uid"`
		} `json:"nodes"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("parse uids: %w", err)
	}
	uids := make(map[string]string)
	for _, node := range result.Nodes {
		if node.ID == "" || node.UID == "" {
			continue
		}
		uids[node.ID] = node.UID
	}
	return uids, nil
}

// buildUIDQuery builds a DQL query to fetch UIDs for IDs at a snapshot.
func buildUIDQuery(repoRef core.ArtifactRef, ids []string, snapshot int64, typeName string) string {
	parts := make([]string, 0, len(ids))
	for _, id := range ids {
		if strings.TrimSpace(id) == "" {
			continue
		}
		parts = append(parts, fmt.Sprintf("eq(id, %q)", id))
	}
	filter := []string{
		fmt.Sprintf("type(%s)", typeName),
		artifactBranchFilter(repoRef),
	}
	if snapshot != 0 {
		filter = append(filter, snapshotAtFilter(snapshot))
	}
	if len(parts) > 0 {
		filter = append(filter, fmt.Sprintf("(%s)", strings.Join(parts, " OR ")))
	}
	return fmt.Sprintf(`{
  nodes(func: eq(artifact_ref, %q)) @filter(%s) {
    uid
    id
  }
}`, artifactRefValue(repoRef), joinFilterClauses(filter...))
}

// writeVector marshals a float32 vector and writes it as a string predicate.
func writeVector(b *strings.Builder, subject, predicate string, values []float32) error {
	if subject == "" || predicate == "" || len(values) == 0 {
		return nil
	}
	raw, err := json.Marshal(values)
	if err != nil {
		return fmt.Errorf("marshal %s: %w", predicate, err)
	}
	writeString(b, subject, predicate, string(raw))
	return nil
}

// writeTime emits a datetime predicate triple.
func writeTime(b *strings.Builder, subject, predicate string, value time.Time) {
	if subject == "" || predicate == "" || value.IsZero() {
		return
	}
	writeString(b, subject, predicate, value.UTC().Format(time.RFC3339Nano))
}

// writeDeletePredicate emits a delete triple for all values of a predicate.
func writeDeletePredicate(b *strings.Builder, subject, predicate string) {
	if subject == "" || predicate == "" {
		return
	}
	fmt.Fprintf(b, "%s <%s> * .\n", subject, predicate)
}

// float64To32 converts float64 slices to float32.
func float64To32(values []float64) []float32 {
	if len(values) == 0 {
		return nil
	}
	out := make([]float32, 0, len(values))
	for _, value := range values {
		out = append(out, float32(value))
	}
	return out
}
