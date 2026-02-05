// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

const (
	// promptTokenLimitPercent caps prompt size as a percentage of the model context window.
	promptTokenLimitPercent = 70
)

// dependencySets groups stdlib and third-party dependency import paths.
type dependencySets struct {
	Stdlib     map[string]struct{} // Stdlib holds standard library import paths.
	ThirdParty map[string]struct{} // ThirdParty holds third-party import paths.
}

// collectDependencySets merges dependency lists across enrichment inputs.
func collectDependencySets(inputs []core.EnrichmentInput) dependencySets {
	sets := dependencySets{
		Stdlib:     make(map[string]struct{}),
		ThirdParty: make(map[string]struct{}),
	}
	for _, input := range inputs {
		for _, dep := range input.DepsStdlib {
			dep = strings.TrimSpace(dep)
			if dep == "" {
				continue
			}
			sets.Stdlib[dep] = struct{}{}
		}
		for _, dep := range input.DepsThirdParty {
			dep = strings.TrimSpace(dep)
			if dep == "" {
				continue
			}
			sets.ThirdParty[dep] = struct{}{}
		}
	}
	return sets
}

// promptTokenLimit returns the prompt token ceiling for a context window.
func promptTokenLimit(contextWindow int) (int, error) {
	if contextWindow <= 0 {
		return 0, fmt.Errorf("context window must be positive")
	}
	limit := contextWindow * promptTokenLimitPercent / 100
	if limit <= 0 {
		return 0, fmt.Errorf("prompt token limit is zero")
	}
	return limit, nil
}

// buildPromptExternalDocs merges docstrings with dependency names and trim flags.
func buildPromptExternalDocs(docstrings map[string]string, deps dependencySets, includeStdlibDocs, includeThirdPartyDocs bool) map[string]string {
	output := make(map[string]string, len(docstrings)+len(deps.Stdlib)+len(deps.ThirdParty))
	for key, doc := range docstrings {
		trimmed := strings.TrimSpace(doc)
		if trimmed == "" {
			continue
		}
		switch {
		case docKeyMatchesDependency(key, deps.Stdlib):
			if includeStdlibDocs {
				output[key] = trimmed
			} else {
				output[key] = ""
			}
		case docKeyMatchesDependency(key, deps.ThirdParty):
			if includeThirdPartyDocs {
				output[key] = trimmed
			} else {
				output[key] = ""
			}
		default:
			output[key] = trimmed
		}
	}
	for dep := range deps.Stdlib {
		if _, ok := output[dep]; !ok {
			output[dep] = ""
		}
	}
	for dep := range deps.ThirdParty {
		if _, ok := output[dep]; !ok {
			output[dep] = ""
		}
	}
	return output
}

// docKeyMatchesDependency reports whether a doc key belongs to a dependency import path.
func docKeyMatchesDependency(docKey string, deps map[string]struct{}) bool {
	docKey = strings.TrimSpace(docKey)
	if docKey == "" || len(deps) == 0 {
		return false
	}
	if _, ok := deps[docKey]; ok {
		return true
	}
	for dep := range deps {
		if strings.HasPrefix(docKey, dep+"/") {
			return true
		}
	}
	return false
}
