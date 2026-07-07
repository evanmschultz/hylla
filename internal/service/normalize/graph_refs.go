package normalize

import "strings"

// DedupeStringList trims whitespace from each value, skips empty values after
// trimming, and returns a new slice containing only the unique values in
// first-seen order. The original slice is not modified. Values that become
// empty after trimming are treated as absent and never appear in the output.
func DedupeStringList(values []string) []string {
	seen := map[string]struct{}{}
	out := make([]string, 0, len(values))
	for _, value := range values {
		value = strings.TrimSpace(value)
		if value == "" {
			continue
		}
		if _, ok := seen[value]; ok {
			continue
		}
		seen[value] = struct{}{}
		out = append(out, value)
	}
	return out
}

// NormalizedGraphRefs deduplicates and trims the provided graph ref list using
// DedupeStringList. If the resulting list is non-empty it is returned directly.
// If the list is empty and defaultGraph is non-empty (after trimming), a
// single-element slice containing the trimmed default is returned. If both are
// empty the function returns nil, signalling that no usable graph ref was
// provided.
func NormalizedGraphRefs(graphRefs []string, defaultGraph string) []string {
	refs := DedupeStringList(graphRefs)
	if len(refs) > 0 {
		return refs
	}
	defaultGraph = strings.TrimSpace(defaultGraph)
	if defaultGraph == "" {
		return nil
	}
	return []string{defaultGraph}
}
