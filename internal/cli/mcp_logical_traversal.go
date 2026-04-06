// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strconv"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// logicalTraversalNode captures the stable logical relationship fields MCP traversal needs.
type logicalTraversalNode struct {
	ID               string                    `json:"id"`                            // ID is the stable logical node ID.
	ArtifactRef      string                    `json:"artifact_ref"`                  // ArtifactRef identifies the artifact lineage for the node.
	Branch           string                    `json:"branch,omitempty"`              // Branch is the git branch for the node.
	SourceID         string                    `json:"source_id,omitempty"`           // SourceID is the canonical repository/module identifier.
	ParentID         string                    `json:"parent_id,omitempty"`           // ParentID is the stable container ID when present.
	FilePath         string                    `json:"file_path,omitempty"`           // FilePath is the file containing the block when present.
	BlockKind        string                    `json:"block_kind,omitempty"`          // BlockKind identifies the code block kind when present.
	TailSymbol       string                    `json:"tail_symbol,omitempty"`         // TailSymbol stores the searchable tail symbol when present.
	Visibility       string                    `json:"visibility,omitempty"`          // Visibility records identifier visibility when present.
	Internal         bool                      `json:"internal,omitempty"`            // Internal reports whether the node lives under an internal package path.
	IsTest           bool                      `json:"is_test,omitempty"`             // IsTest reports whether the node belongs to test-only code.
	ContainsIDs      []string                  `json:"contains_ids,omitempty"`        // ContainsIDs lists stable child IDs owned by this node.
	DependsOnIDs     []string                  `json:"depends_on_ids,omitempty"`      // DependsOnIDs lists stable structural dependency targets owned by this block.
	DefinesValueOfID string                    `json:"defines_value_of_id,omitempty"` // DefinesValueOfID points at the stable definition target when present.
	DepsProject      []string                  `json:"deps_project,omitempty"`        // DepsProject remains broader dependency metadata for enrichment/search.
	DepsPackage      []string                  `json:"deps_package,omitempty"`        // DepsPackage lists stable package IDs referenced by this package.
	DgraphTypes      []string                  `json:"dgraph.type,omitempty"`         // DgraphTypes captures the backing Dgraph types for root typing.
	Contains         []logicalTraversalEdgeRef `json:"code.contains,omitempty"`
	DependsOn        []logicalTraversalEdgeRef `json:"code.depends_on,omitempty"`
	DependsOnPackage []logicalTraversalEdgeRef `json:"code.depends_on_package,omitempty"`
	DefinesValueOf   []logicalTraversalEdgeRef `json:"code.defines_value_of,omitempty"`
}

// logicalTraversalEdgeRef captures one legacy raw edge target with its stable logical ID.
type logicalTraversalEdgeRef struct {
	ID string `json:"id"`
}

const logicalTraversalNodeFields = `
    id
    artifact_ref
    branch
    source_id
    parent_id
    file_path
    block_kind
    tail_symbol
    visibility
    internal
    is_test
    contains_ids
    depends_on_ids
    defines_value_of_id
    deps_project
    deps_package
    dgraph.type
    code.contains { id }
    code.depends_on { id }
    code.depends_on_package { id }
    code.defines_value_of { id }
`

// logicalTraversalScope describes one MCP traversal execution context.
type logicalTraversalScope struct {
	storage   ports.StoragePort
	repoRef   core.ArtifactRef
	sourceID  string
	snapshot  int64
	scope     string
	rootScope string
}

// loadRoot loads the scoped root node by stable ID.
func (s logicalTraversalScope) loadRoot(ctx context.Context, nodeID string) (*logicalTraversalNode, error) {
	query := fmt.Sprintf(`{
  q(func: eq(id, %s), first: 1) @filter(%s) {%s
  }
}`, dqlQuote(nodeID), s.rootScope, logicalTraversalNodeFields)
	nodes, err := queryLogicalTraversalNodes(ctx, s.storage, query)
	if err != nil {
		return nil, err
	}
	if len(nodes) == 0 {
		return nil, nil
	}
	return &nodes[0], nil
}

// refsScopeFilter resolves the logical refs.find filter for one expansion.
func (s logicalTraversalScope) refsScopeFilter(edge string, inbound bool) string {
	return findReferencesTraversalFilter(edge, inbound, s.scope, s.repoRef, s.sourceID, s.snapshot)
}

// navScopeFilter resolves the logical graph.nav filter for one expansion.
func (s logicalTraversalScope) navScopeFilter() string {
	return navTraversalFilter(s.scope, s.repoRef, s.sourceID, s.snapshot)
}

// findReferencesPayload builds the refs.find response envelope using logical traversal.
func (s logicalTraversalScope) findReferencesPayload(ctx context.Context, nodeID string, edge string, inbound bool, limit int) ([]byte, error) {
	root, err := s.loadRoot(ctx, nodeID)
	if err != nil {
		return nil, err
	}
	if root == nil {
		return marshalLogicalTraversalEnvelope("root", []any{})
	}
	filter := s.refsScopeFilter(edge, inbound)
	refs, err := s.expandScopedEdge(ctx, *root, edge, inbound, limit, filter)
	if err != nil {
		return nil, err
	}
	payload := map[string]any{
		"root": []any{
			map[string]any{
				"id":           root.ID,
				"artifact_ref": root.ArtifactRef,
				"branch":       root.Branch,
				"source_id":    root.SourceID,
				"parent_id":    root.ParentID,
				"file_path":    root.FilePath,
				"block_kind":   root.BlockKind,
				"refs":         logicalNodesToMaps(refs),
			},
		},
	}
	return marshalLogicalTraversalEnvelope("root", payload["root"])
}

// graphNavPayload builds the graph.nav payload tree using logical traversal.
func (s logicalTraversalScope) graphNavPayload(ctx context.Context, nodeID string, edge string, inbound bool, limit int, depth int) ([]byte, error) {
	root, err := s.loadRoot(ctx, nodeID)
	if err != nil {
		return nil, err
	}
	if root == nil {
		return marshalLogicalTraversalEnvelope("nav", []any{})
	}
	edgeField := edge
	if inbound {
		edgeField = "~" + edge
	}
	rootMap, err := s.expandNavNode(ctx, *root, edge, edgeField, inbound, depth, nil)
	if err != nil {
		return nil, err
	}
	return marshalLogicalTraversalEnvelope("nav", []any{rootMap})
}

// expandNavNode recursively expands one graph.nav node while preventing loops on the current path.
func (s logicalTraversalScope) expandNavNode(ctx context.Context, node logicalTraversalNode, edge string, edgeField string, inbound bool, depth int, path map[string]struct{}) (map[string]any, error) {
	item := logicalNodeToMap(node)
	if depth <= 0 {
		return item, nil
	}
	if path == nil {
		path = make(map[string]struct{})
	}
	key := graphNavKey(graphNavItem{
		ID:          node.ID,
		ArtifactRef: node.ArtifactRef,
		Branch:      node.Branch,
	})
	if _, exists := path[key]; exists {
		return item, nil
	}
	nextPath := cloneStringSet(path)
	nextPath[key] = struct{}{}
	children, err := s.expandScopedEdge(ctx, node, edge, inbound, 0, s.navScopeFilter())
	if err != nil {
		return nil, err
	}
	if len(children) == 0 {
		return item, nil
	}
	nested := make([]any, 0, len(children))
	for _, child := range children {
		childMap, err := s.expandNavNode(ctx, child, edge, edgeField, inbound, depth-1, nextPath)
		if err != nil {
			return nil, err
		}
		nested = append(nested, childMap)
	}
	item[edgeField] = nested
	return item, nil
}

// nodeFullPayload builds the node.full payload using logical edges instead of raw edge traversal.
func (s logicalTraversalScope) nodeFullPayload(ctx context.Context, nodeID string, limit int) ([]byte, error) {
	root, err := s.loadRoot(ctx, nodeID)
	if err != nil {
		return nil, err
	}
	if root == nil {
		return marshalLogicalTraversalEnvelope("node", []any{})
	}
	rootPayload, err := loadNodeFullRootPayload(ctx, s.storage, nodeID, s.rootScope)
	if err != nil {
		return nil, err
	}
	rootMap := nodeFullRootNode(rootPayload)
	if rootMap == nil {
		return marshalLogicalTraversalEnvelope("node", []any{})
	}
	filter := traversalFilter(s.scope, s.repoRef, s.sourceID, s.snapshot)
	definesValueOf, err := s.expandScopedEdge(ctx, *root, "code.defines_value_of", false, limit, filter)
	if err != nil {
		return nil, err
	}
	callers, err := s.expandScopedEdge(ctx, *root, "code.depends_on", true, limit, filter)
	if err != nil {
		return nil, err
	}
	callersPkg, err := s.expandScopedEdge(ctx, *root, "code.depends_on_package", true, limit, filter)
	if err != nil {
		return nil, err
	}
	contains, err := s.expandScopedEdge(ctx, *root, "code.contains", true, limit, filter)
	if err != nil {
		return nil, err
	}
	outboundContains, err := s.expandScopedEdge(ctx, *root, "code.contains", false, limit, filter)
	if err != nil {
		return nil, err
	}
	outboundDependsOn, err := s.expandScopedEdge(ctx, *root, "code.depends_on", false, limit, filter)
	if err != nil {
		return nil, err
	}
	outboundPackageDeps, err := s.expandScopedEdge(ctx, *root, "code.depends_on_package", false, limit, filter)
	if err != nil {
		return nil, err
	}
	delete(rootMap, "code.contains")
	delete(rootMap, "code.depends_on")
	delete(rootMap, "code.depends_on_package")
	delete(rootMap, "code.defines_value_of")
	rootMap["code.contains"] = logicalNodesToMaps(outboundContains)
	rootMap["code.depends_on"] = logicalNodesToMaps(outboundDependsOn)
	rootMap["code.depends_on_package"] = logicalNodesToMaps(outboundPackageDeps)
	rootMap["code.defines_value_of"] = logicalNodesToMaps(definesValueOf)
	rootMap["defines_value_of"] = logicalNodesToMaps(definesValueOf)
	rootMap["callers"] = logicalNodesToMaps(callers)
	rootMap["callers_pkg"] = logicalNodesToMaps(callersPkg)
	rootMap["contains"] = logicalNodesToMaps(contains)
	return json.Marshal(rootPayload)
}

// expandScopedEdge loads one edge expansion with an explicit traversal filter override.
func (s logicalTraversalScope) expandScopedEdge(ctx context.Context, node logicalTraversalNode, edge string, inbound bool, limit int, filter string) ([]logicalTraversalNode, error) {
	switch edge {
	case "code.contains":
		if inbound {
			scalar, err := queryLogicalNodesByScalarMatch(ctx, s.storage, "", "contains_ids", node.ID, filter, limit)
			if err != nil {
				return nil, err
			}
			legacy, err := s.queryLegacyReverseEdge(ctx, node.ID, edge, filter, limit)
			if err != nil {
				return nil, err
			}
			return mergeLogicalTraversalGroups(limit, scalar, legacy), nil
		}
		return queryLogicalNodesByIDs(ctx, s.storage, "", node.effectiveContainsIDs(), filter, limit)
	case "code.depends_on":
		if inbound {
			scalar, err := queryLogicalNodesByScalarMatch(ctx, s.storage, "code.Block", "depends_on_ids", node.ID, filter, limit)
			if err != nil {
				return nil, err
			}
			legacy, err := s.queryLegacyReverseEdge(ctx, node.ID, edge, filter, limit)
			if err != nil {
				return nil, err
			}
			return mergeLogicalTraversalGroups(limit, scalar, legacy), nil
		}
		return queryLogicalNodesByIDs(ctx, s.storage, "code.Block", node.effectiveDependsOnIDs(), filter, limit)
	case "code.depends_on_package":
		if inbound {
			scalar, err := queryLogicalNodesByScalarMatch(ctx, s.storage, "code.Package", "deps_package", node.ID, filter, limit)
			if err != nil {
				return nil, err
			}
			legacy, err := s.queryLegacyReverseEdge(ctx, node.ID, edge, filter, limit)
			if err != nil {
				return nil, err
			}
			return mergeLogicalTraversalGroups(limit, scalar, legacy), nil
		}
		return queryLogicalNodesByIDs(ctx, s.storage, "code.Package", node.effectiveDepsPackageIDs(), filter, limit)
	case "code.defines_value_of":
		if inbound {
			scalar, err := queryLogicalNodesByScalarMatch(ctx, s.storage, "code.Block", "defines_value_of_id", node.ID, filter, limit)
			if err != nil {
				return nil, err
			}
			legacy, err := s.queryLegacyReverseEdge(ctx, node.ID, edge, filter, limit)
			if err != nil {
				return nil, err
			}
			return mergeLogicalTraversalGroups(limit, scalar, legacy), nil
		}
		targetID := strings.TrimSpace(node.effectiveDefinesValueOfID())
		if targetID == "" {
			return nil, nil
		}
		return queryLogicalNodesByIDs(ctx, s.storage, "code.Block", []string{targetID}, filter, limit)
	default:
		return nil, fmt.Errorf("unknown logical edge %q", edge)
	}
}

// queryLegacyReverseEdge falls back to reverse UID-edge traversal for pre-migration live rows that lack scalar logical fields.
func (s logicalTraversalScope) queryLegacyReverseEdge(ctx context.Context, nodeID string, edge string, filter string, limit int) ([]logicalTraversalNode, error) {
	edgeArgs := ""
	if limit > 0 {
		edgeArgs = fmt.Sprintf(" (first: %d)", limit)
	}
	filterClause := ""
	if strings.TrimSpace(filter) != "" {
		filterClause = fmt.Sprintf(" @filter(%s)", filter)
	}
	query := fmt.Sprintf(`{
  root(func: eq(id, %s), first: 1) @filter(%s) {
    refs: ~%s%s%s {%s
    }
  }
}`, dqlQuote(nodeID), s.rootScope, edge, edgeArgs, filterClause, logicalTraversalNodeFields)
	return queryLogicalTraversalRefs(ctx, s.storage, query)
}

// effectiveContainsIDs returns the preferred stable child IDs for outbound contains traversal.
func (n logicalTraversalNode) effectiveContainsIDs() []string {
	return fallbackLogicalIDs(n.ContainsIDs, logicalTraversalEdgeIDs(n.Contains))
}

// effectiveDependsOnIDs returns the preferred stable block dependency IDs for outbound depends_on traversal.
func (n logicalTraversalNode) effectiveDependsOnIDs() []string {
	return fallbackLogicalIDs(n.DependsOnIDs, logicalTraversalEdgeIDs(n.DependsOn))
}

// effectiveDepsPackageIDs returns the preferred stable package dependency IDs for outbound depends_on_package traversal.
func (n logicalTraversalNode) effectiveDepsPackageIDs() []string {
	return fallbackLogicalIDs(n.DepsPackage, logicalTraversalEdgeIDs(n.DependsOnPackage))
}

// effectiveDefinesValueOfID returns the preferred stable define target ID for outbound defines_value_of traversal.
func (n logicalTraversalNode) effectiveDefinesValueOfID() string {
	return firstNonEmptyLogicalTraversal(strings.TrimSpace(n.DefinesValueOfID), firstLogicalTraversalEdgeID(n.DefinesValueOf))
}

// queryLogicalNodesByIDs loads logical nodes by stable ID with an optional type filter.
func queryLogicalNodesByIDs(ctx context.Context, storage ports.StoragePort, typeExpr string, ids []string, filter string, limit int) ([]logicalTraversalNode, error) {
	ids = sanitizeLogicalIDs(ids)
	if len(ids) == 0 {
		return nil, nil
	}
	filterClauses := make([]string, 0, 3)
	if trimmedType := strings.TrimSpace(typeExpr); trimmedType != "" {
		filterClauses = append(filterClauses, "type("+trimmedType+")")
	}
	if strings.TrimSpace(filter) != "" {
		filterClauses = append(filterClauses, filter)
	}
	filterClauses = append(filterClauses, "("+buildLogicalIDFilter(ids)+")")
	first := len(ids)
	if limit > 0 && limit < first {
		first = limit
	}
	query := fmt.Sprintf(`{
  q(func: has(id), first: %d) @filter(%s) {%s
  }
}`, max(first, 1), joinFilterClauses(filterClauses...), logicalTraversalNodeFields)
	return queryLogicalTraversalNodes(ctx, storage, query)
}

// queryLogicalNodesByScalarMatch loads nodes whose logical scalar/list field matches one target ID.
func queryLogicalNodesByScalarMatch(ctx context.Context, storage ports.StoragePort, typeExpr string, predicate string, value string, filter string, limit int) ([]logicalTraversalNode, error) {
	filterClauses := make([]string, 0, 2)
	if trimmedType := strings.TrimSpace(typeExpr); trimmedType != "" {
		filterClauses = append(filterClauses, "type("+trimmedType+")")
	}
	if strings.TrimSpace(filter) != "" {
		filterClauses = append(filterClauses, filter)
	}
	query := fmt.Sprintf(`{
  q(func: eq(%s, %s)%s) @filter(%s) {%s
  }
}`, predicate, dqlQuote(value), dqlFirst(limit), joinFilterClauses(filterClauses...), logicalTraversalNodeFields)
	return queryLogicalTraversalNodes(ctx, storage, query)
}

// queryLogicalTraversalNodes runs one logical traversal query and decodes the result rows.
func queryLogicalTraversalNodes(ctx context.Context, storage ports.StoragePort, query string) ([]logicalTraversalNode, error) {
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return nil, err
	}
	var payload struct {
		Q    []logicalTraversalNode `json:"q"`
		Data struct {
			Q []logicalTraversalNode `json:"q"`
		} `json:"data"`
	}
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, fmt.Errorf("decode logical traversal nodes: %w", err)
	}
	nodes := payload.Q
	if len(nodes) == 0 && len(payload.Data.Q) > 0 {
		nodes = payload.Data.Q
	}
	sort.Slice(nodes, func(i, j int) bool {
		if nodes[i].ArtifactRef != nodes[j].ArtifactRef {
			return nodes[i].ArtifactRef < nodes[j].ArtifactRef
		}
		if nodes[i].Branch != nodes[j].Branch {
			return nodes[i].Branch < nodes[j].Branch
		}
		return nodes[i].ID < nodes[j].ID
	})
	return dedupeLogicalTraversalNodes(nodes), nil
}

// queryLogicalTraversalRefs decodes nested root.refs payloads from reverse-edge fallback queries.
func queryLogicalTraversalRefs(ctx context.Context, storage ports.StoragePort, query string) ([]logicalTraversalNode, error) {
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return nil, err
	}
	var payload struct {
		Root []struct {
			Refs []logicalTraversalNode `json:"refs"`
		} `json:"root"`
		Data struct {
			Root []struct {
				Refs []logicalTraversalNode `json:"refs"`
			} `json:"root"`
		} `json:"data"`
	}
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, fmt.Errorf("decode logical traversal refs: %w", err)
	}
	roots := payload.Root
	if len(roots) == 0 && len(payload.Data.Root) > 0 {
		roots = payload.Data.Root
	}
	refs := make([]logicalTraversalNode, 0)
	for _, root := range roots {
		refs = append(refs, root.Refs...)
	}
	sort.Slice(refs, func(i, j int) bool {
		if refs[i].ArtifactRef != refs[j].ArtifactRef {
			return refs[i].ArtifactRef < refs[j].ArtifactRef
		}
		if refs[i].Branch != refs[j].Branch {
			return refs[i].Branch < refs[j].Branch
		}
		return refs[i].ID < refs[j].ID
	})
	return dedupeLogicalTraversalNodes(refs), nil
}

// loadNodeFullRootPayload loads the base node.full root payload without reverse edge traversal.
func loadNodeFullRootPayload(ctx context.Context, storage ports.StoragePort, nodeID string, rootFilter string) (map[string]any, error) {
	query := fmt.Sprintf(`{
  node(func: eq(id, %s), first: 1) @filter(%s) {
    expand(_all_)
    dgraph.type
  }
}`, dqlQuote(nodeID), rootFilter)
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return nil, err
	}
	var payload map[string]any
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, fmt.Errorf("decode node_full root payload: %w", err)
	}
	return payload, nil
}

// nodeFullRootNode returns the first root node map from a node.full payload.
func nodeFullRootNode(payload map[string]any) map[string]any {
	if payload == nil {
		return nil
	}
	data := payload
	if nested, ok := payload["data"].(map[string]any); ok {
		data = nested
	}
	nodes, ok := data["node"].([]any)
	if !ok || len(nodes) == 0 {
		return nil
	}
	root, _ := nodes[0].(map[string]any)
	return root
}

// logicalNodesToMaps converts logical traversal nodes into response maps.
func logicalNodesToMaps(nodes []logicalTraversalNode) []any {
	mapped := make([]any, 0, len(nodes))
	for _, node := range nodes {
		mapped = append(mapped, logicalNodeToMap(node))
	}
	return mapped
}

// logicalNodeToMap converts one logical traversal node into a stable response map.
func logicalNodeToMap(node logicalTraversalNode) map[string]any {
	return map[string]any{
		"id":           node.ID,
		"artifact_ref": node.ArtifactRef,
		"branch":       node.Branch,
		"source_id":    node.SourceID,
		"parent_id":    node.ParentID,
		"file_path":    node.FilePath,
		"block_kind":   node.BlockKind,
		"tail_symbol":  node.TailSymbol,
		"visibility":   node.Visibility,
		"internal":     node.Internal,
		"is_test":      node.IsTest,
	}
}

// dedupeLogicalTraversalNodes removes duplicates while preserving stable order.
func dedupeLogicalTraversalNodes(nodes []logicalTraversalNode) []logicalTraversalNode {
	if len(nodes) == 0 {
		return nil
	}
	seen := make(map[string]struct{}, len(nodes))
	deduped := make([]logicalTraversalNode, 0, len(nodes))
	for _, node := range nodes {
		key := strings.TrimSpace(node.ArtifactRef) + "\x00" + strings.TrimSpace(node.Branch) + "\x00" + strings.TrimSpace(node.ID)
		if _, exists := seen[key]; exists {
			continue
		}
		seen[key] = struct{}{}
		deduped = append(deduped, node)
	}
	return deduped
}

// mergeLogicalTraversalGroups merges multiple traversal result groups and reapplies the caller limit after dedupe.
func mergeLogicalTraversalGroups(limit int, groups ...[]logicalTraversalNode) []logicalTraversalNode {
	merged := make([]logicalTraversalNode, 0)
	for _, group := range groups {
		merged = append(merged, group...)
	}
	merged = dedupeLogicalTraversalNodes(merged)
	if limit > 0 && len(merged) > limit {
		return merged[:limit]
	}
	return merged
}

// marshalLogicalTraversalEnvelope preserves the legacy MCP response shape with a top-level data envelope.
func marshalLogicalTraversalEnvelope(key string, value any) ([]byte, error) {
	return json.Marshal(map[string]any{
		"data": map[string]any{
			key: value,
		},
	})
}

// buildLogicalIDFilter builds an OR filter across stable node IDs.
func buildLogicalIDFilter(ids []string) string {
	clauses := make([]string, 0, len(ids))
	for _, id := range sanitizeLogicalIDs(ids) {
		clauses = append(clauses, fmt.Sprintf("eq(id, %s)", dqlQuote(id)))
	}
	return strings.Join(clauses, " OR ")
}

// sanitizeLogicalIDs trims IDs and removes empties and duplicates.
func sanitizeLogicalIDs(ids []string) []string {
	if len(ids) == 0 {
		return nil
	}
	seen := make(map[string]struct{}, len(ids))
	clean := make([]string, 0, len(ids))
	for _, id := range ids {
		id = strings.TrimSpace(id)
		if id == "" {
			continue
		}
		if _, exists := seen[id]; exists {
			continue
		}
		seen[id] = struct{}{}
		clean = append(clean, id)
	}
	sort.Strings(clean)
	return clean
}

// fallbackLogicalIDs prefers migrated scalar IDs and falls back to legacy raw edge IDs when needed.
func fallbackLogicalIDs(primary []string, fallback []string) []string {
	merged := make([]string, 0, len(primary)+len(fallback))
	merged = append(merged, primary...)
	merged = append(merged, fallback...)
	return sanitizeLogicalIDs(merged)
}

// logicalTraversalEdgeIDs extracts stable logical IDs from legacy raw edge payloads.
func logicalTraversalEdgeIDs(edges []logicalTraversalEdgeRef) []string {
	if len(edges) == 0 {
		return nil
	}
	ids := make([]string, 0, len(edges))
	for _, edge := range edges {
		if id := strings.TrimSpace(edge.ID); id != "" {
			ids = append(ids, id)
		}
	}
	return sanitizeLogicalIDs(ids)
}

// firstLogicalTraversalEdgeID returns the first non-empty logical ID from a legacy raw edge payload.
func firstLogicalTraversalEdgeID(edges []logicalTraversalEdgeRef) string {
	for _, edge := range edges {
		if id := strings.TrimSpace(edge.ID); id != "" {
			return id
		}
	}
	return ""
}

// firstNonEmptyLogicalTraversal returns the first non-empty trimmed string.
func firstNonEmptyLogicalTraversal(values ...string) string {
	for _, value := range values {
		value = strings.TrimSpace(value)
		if value != "" {
			return value
		}
	}
	return ""
}

// dqlQuote returns a DQL-safe quoted string literal.
func dqlQuote(value string) string {
	return strconv.Quote(strings.TrimSpace(value))
}

// dqlFirst renders an optional first clause for root functions.
func dqlFirst(limit int) string {
	if limit <= 0 {
		return ""
	}
	return fmt.Sprintf(", first: %d", limit)
}

// cloneStringSet copies one string set.
func cloneStringSet(values map[string]struct{}) map[string]struct{} {
	if len(values) == 0 {
		return map[string]struct{}{}
	}
	cloned := make(map[string]struct{}, len(values))
	for key := range values {
		cloned[key] = struct{}{}
	}
	return cloned
}
