// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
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

// buildGroupContextIDs collects dependency and child IDs that live outside the work item.
func buildGroupContextIDs(inputs []core.EnrichmentInput, blockWorkByID map[string]string, taskIDs map[string]struct{}, workID string, parentByID map[string]string) []string {
	deps := make(map[string]struct{})
	for _, input := range inputs {
		for _, dep := range input.DepsProject {
			if _, ok := taskIDs[dep]; !ok {
				continue
			}
			if isAncestor(parentByID, dep, input.ID) {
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
				deps[child] = struct{}{}
			}
		}
	}
	return mapKeysSorted(deps)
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
