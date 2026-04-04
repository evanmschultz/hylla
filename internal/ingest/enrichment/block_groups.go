// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"sort"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// buildParentByID maps block IDs to their parent block IDs when the parent is also a block.
func buildParentByID(inputs map[string]core.EnrichmentInput) map[string]string {
	parentByID := make(map[string]string, len(inputs))
	for id, input := range inputs {
		parent := strings.TrimSpace(input.ParentID)
		if parent == "" {
			continue
		}
		if _, ok := inputs[parent]; !ok {
			continue
		}
		parentByID[id] = parent
	}
	return parentByID
}

// isAncestor reports whether ancestorID is an ancestor of nodeID in the parent chain.
func isAncestor(parentByID map[string]string, ancestorID, nodeID string) bool {
	current := nodeID
	for {
		parent, ok := parentByID[current]
		if !ok || parent == "" {
			return false
		}
		if parent == ancestorID {
			return true
		}
		current = parent
	}
}

// buildProjectDepGraph builds a normalized in-repo dependency graph keyed by block ID.
func buildProjectDepGraph(inputs map[string]core.EnrichmentInput, taskIDs map[string]struct{}) map[string][]string {
	graph := make(map[string][]string, len(inputs))
	for id, input := range inputs {
		if _, ok := taskIDs[id]; !ok {
			continue
		}
		if len(input.DepsProject) == 0 {
			continue
		}
		seen := make(map[string]struct{}, len(input.DepsProject))
		for _, dep := range input.DepsProject {
			dep = strings.TrimSpace(dep)
			if dep == "" {
				continue
			}
			if _, ok := taskIDs[dep]; !ok {
				continue
			}
			if _, ok := inputs[dep]; !ok {
				continue
			}
			if _, ok := seen[dep]; ok {
				continue
			}
			seen[dep] = struct{}{}
			graph[id] = append(graph[id], dep)
		}
		sort.Strings(graph[id])
	}
	return graph
}

// buildGroupContextSets collects child and dependency IDs that live outside the work item.
func buildGroupContextSets(inputs []core.EnrichmentInput, blockWorkByID map[string]string, taskIDs map[string]struct{}, workID string, parentByID map[string]string, depGraph map[string][]string, ancestorCache map[string]map[string]struct{}) ([]string, []string) {
	deps := make(map[string]struct{})
	children := make(map[string]struct{})
	for _, input := range inputs {
		ancestors := ancestorsForNode(parentByID, input.ID, ancestorCache)
		for _, dep := range input.DepsProject {
			if _, ok := taskIDs[dep]; !ok {
				continue
			}
			if isAncestor(parentByID, dep, input.ID) {
				continue
			}
			if depReachesAnyAncestor(dep, ancestors, depGraph) {
				continue
			}
			if blockWorkByID[dep] != workID {
				deps[dep] = struct{}{}
			}
		}
		for _, child := range input.ChildIDs {
			if _, ok := taskIDs[child]; !ok {
				continue
			}
			if blockWorkByID[child] != workID {
				children[child] = struct{}{}
			}
		}
	}
	return mapKeysSorted(children), mapKeysSorted(deps)
}

// ancestorsForNode resolves and caches the lexical ancestor set for one block ID.
func ancestorsForNode(parentByID map[string]string, nodeID string, cache map[string]map[string]struct{}) map[string]struct{} {
	if cached, ok := cache[nodeID]; ok {
		return cached
	}
	ancestors := make(map[string]struct{})
	current := nodeID
	for {
		parent, ok := parentByID[current]
		if !ok || parent == "" {
			break
		}
		if _, seen := ancestors[parent]; seen {
			break
		}
		ancestors[parent] = struct{}{}
		current = parent
	}
	cache[nodeID] = ancestors
	return ancestors
}

// depReachesAnyAncestor reports whether depID can reach a lexical ancestor via project deps.
func depReachesAnyAncestor(depID string, ancestors map[string]struct{}, depGraph map[string][]string) bool {
	if depID == "" || len(ancestors) == 0 {
		return false
	}
	stack := []string{depID}
	visited := make(map[string]struct{})
	for len(stack) > 0 {
		last := len(stack) - 1
		current := stack[last]
		stack = stack[:last]
		if _, ok := visited[current]; ok {
			continue
		}
		visited[current] = struct{}{}
		if _, ok := ancestors[current]; ok {
			return true
		}
		for _, dep := range depGraph[current] {
			if _, ok := visited[dep]; ok {
				continue
			}
			stack = append(stack, dep)
		}
	}
	return false
}

// resolveGroupBlockKind selects a prompt template kind for a block work item.
func resolveGroupBlockKind(inputs []core.EnrichmentInput) core.BlockKind {
	if len(inputs) == 0 {
		return core.BlockKindGenericFunc
	}
	kinds := blockKindSet(inputs)
	if len(kinds) == 1 {
		for kind := range kinds {
			return kind
		}
	}
	funcLike := false
	typeLike := false
	for kind := range kinds {
		switch kind {
		case core.BlockKindFunc, core.BlockKindMethod, core.BlockKindInit, core.BlockKindGenericFunc:
			funcLike = true
		case core.BlockKindStruct, core.BlockKindInterface, core.BlockKindTypeAlias, core.BlockKindGenericType, core.BlockKindConst, core.BlockKindVar:
			typeLike = true
		default:
			funcLike = true
		}
	}
	if funcLike && !typeLike {
		return core.BlockKindGenericFunc
	}
	if typeLike && !funcLike {
		return core.BlockKindGenericType
	}
	return core.BlockKindGenericFunc
}

// blockKindLabel returns a readable block kind label for prompt rendering.
func blockKindLabel(kind core.BlockKind, inputs []core.EnrichmentInput) string {
	if len(blockKindSet(inputs)) > 1 {
		return "block group"
	}
	return string(kind)
}

// blockKindSet collects the distinct block kinds present in a work item.
func blockKindSet(inputs []core.EnrichmentInput) map[core.BlockKind]struct{} {
	kinds := make(map[core.BlockKind]struct{}, len(inputs))
	for _, input := range inputs {
		if input.BlockKind == "" {
			continue
		}
		kinds[input.BlockKind] = struct{}{}
	}
	return kinds
}
