package normalize

import "fmt"

// NormalizeLimit resolves a caller-supplied limit to a sensible value and
// enforces a hard cap. It applies the following rules in order:
//
//  1. If value is ≤ 0, substitute defaultValue.
//  2. If the result is still ≤ 0, return an error — a positive limit is required.
//  3. If the result exceeds max, return an error — the hard cap is non-negotiable.
//
// This is a byte-for-byte semantic port of normalizeLimit in
// internal/cli/mcp_queries.go; symbol visibility is the only change.
func NormalizeLimit(value int, defaultValue int, max int) (int, error) {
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
