// Package normalize provides input-normalization helpers for MCP tool handlers.
// It centralizes validation and canonicalization of caller-supplied parameters
// (search types, node types, embedding fields, limits, graph refs) so that each
// MCP handler can delegate preprocessing to a single, well-tested package rather
// than duplicating the logic inline. The package has no dependency on internal/cli
// or any other internal package; it uses only the standard library.
package normalize

import (
	"fmt"
	"strings"
)

// SearchSource identifies the origin strategy used for a search operation.
// It is a defined string type so that callers and switch expressions receive
// compile-time type safety when comparing against the two enumerated constants.
type SearchSource string

const (
	// SearchSourceKeyword marks a keyword-based (inverted-index) search source.
	// Use this constant — rather than the bare string — in switch cases and
	// slice literals so that typos are caught at compile time.
	SearchSourceKeyword SearchSource = "keyword"

	// SearchSourceVector marks a vector-embedding (ANN) search source.
	// Use this constant — rather than the bare string — in switch cases and
	// slice literals so that typos are caught at compile time.
	SearchSourceVector SearchSource = "vector"
)

// NormalizeSearchTypes resolves the caller's requested search types or infers
// them from the query inputs.
//
// When requested is empty the function infers the appropriate types:
//   - a non-empty query causes "keyword" to be included
//   - a non-empty queryText or a non-nil/non-empty vector causes "vector" to be included
//   - if neither condition is met an error is returned because at least one type is required
//
// When requested is non-empty, each element is lower-cased and whitespace-trimmed;
// duplicates are silently dropped. An unrecognised value causes an error.
// An empty slice after deduplication causes an error.
//
// This is a byte-for-byte semantic port of normalizeSearchTypes in
// internal/cli/mcp_tools.go; symbol visibility is the only change.
func NormalizeSearchTypes(requested []string, query string, queryText string, vector []float32) ([]string, error) {
	if len(requested) == 0 {
		types := make([]string, 0, 2)
		if strings.TrimSpace(query) != "" {
			types = append(types, string(SearchSourceKeyword))
		}
		if len(vector) > 0 || strings.TrimSpace(queryText) != "" {
			types = append(types, string(SearchSourceVector))
		}
		if len(types) == 0 {
			return nil, fmt.Errorf("search_types are required when query inputs are empty")
		}
		return types, nil
	}
	seen := map[string]struct{}{}
	types := make([]string, 0, len(requested))
	for _, raw := range requested {
		value := strings.ToLower(strings.TrimSpace(raw))
		switch value {
		case string(SearchSourceKeyword), string(SearchSourceVector):
			if _, ok := seen[value]; ok {
				continue
			}
			seen[value] = struct{}{}
			types = append(types, value)
		default:
			return nil, fmt.Errorf("unknown search_type %q", raw)
		}
	}
	if len(types) == 0 {
		return nil, fmt.Errorf("search_types are empty")
	}
	return types, nil
}
