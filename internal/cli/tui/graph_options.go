// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import "strings"

// dedupeGraphOptions removes duplicate graph entries while preserving order.
func dedupeGraphOptions(graphs []GraphOption) []GraphOption {
	seen := map[string]struct{}{}
	deduped := make([]GraphOption, 0, len(graphs))
	for _, graph := range graphs {
		key := strings.TrimSpace(graph.Name)
		if key == "" {
			key = strings.TrimSpace(graph.Label)
		}
		if key == "" {
			key = strings.TrimSpace(graph.Addr)
		}
		if key == "" {
			continue
		}
		if _, ok := seen[key]; ok {
			continue
		}
		seen[key] = struct{}{}
		deduped = append(deduped, graph)
	}
	return deduped
}
