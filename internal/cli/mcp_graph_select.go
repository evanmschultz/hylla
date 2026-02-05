// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// resolveMCPConfigSelection applies graph selection overrides for MCP.
func resolveMCPConfigSelection(config core.Config, options mcpOptions) (core.Config, []string, error) {
	resolved := config
	if strings.TrimSpace(options.DefaultGraph) != "" {
		resolved.MCP.DefaultGraph = strings.TrimSpace(options.DefaultGraph)
	}
	refs := normalizeGraphRefs(options.GraphRefs)
	if len(refs) == 0 {
		return resolved, nil, nil
	}
	filtered, err := filterGraphRegistry(resolved, refs)
	if err != nil {
		return core.Config{}, nil, err
	}
	resolved.Graphs = filtered
	if resolved.MCP.DefaultGraph == "" || !graphRefInRegistry(filtered, resolved.MCP.DefaultGraph) {
		resolved.MCP.DefaultGraph = refs[0]
	}
	return resolved, refs, nil
}

// normalizeGraphRefs trims and de-duplicates graph references.
func normalizeGraphRefs(refs []string) []string {
	seen := map[string]struct{}{}
	normalized := make([]string, 0, len(refs))
	for _, ref := range refs {
		ref = strings.TrimSpace(ref)
		if ref == "" {
			continue
		}
		if _, ok := seen[ref]; ok {
			continue
		}
		seen[ref] = struct{}{}
		normalized = append(normalized, ref)
	}
	return normalized
}

// filterGraphRegistry filters graphs by the requested refs.
func filterGraphRegistry(config core.Config, refs []string) (core.GraphRegistry, error) {
	if len(refs) == 0 {
		return config.Graphs, nil
	}
	filtered := core.GraphRegistry{}
	for _, ref := range refs {
		ref = strings.TrimSpace(ref)
		if ref == "" {
			continue
		}
		if ref == "local" {
			addr := strings.TrimSpace(config.Dgraph.Addr)
			if addr == "" {
				return nil, fmt.Errorf("graph %q missing dgraph addr", ref)
			}
			filtered[ref] = core.GraphConfig{Backend: "dgraph", Addr: addr}
			continue
		}
		if config.Graphs == nil {
			return nil, fmt.Errorf("graph %q not found", ref)
		}
		graph, ok := config.Graphs[ref]
		if !ok {
			return nil, fmt.Errorf("graph %q not found", ref)
		}
		filtered[ref] = graph
	}
	return filtered, nil
}

// graphRefInRegistry reports whether a graph registry contains a ref.
func graphRefInRegistry(registry core.GraphRegistry, ref string) bool {
	if strings.TrimSpace(ref) == "" {
		return false
	}
	if registry == nil {
		return false
	}
	_, ok := registry[ref]
	return ok
}

// dgraphTargetsForMCP resolves the Dgraph-backed graph targets for MCP.
func dgraphTargetsForMCP(config core.Config, refs []string) ([]dgraphGraphTarget, error) {
	if len(refs) == 0 {
		return allDgraphGraphTargets(config)
	}
	targets := make([]dgraphGraphTarget, 0, len(refs))
	for _, ref := range refs {
		ref = strings.TrimSpace(ref)
		if ref == "" {
			continue
		}
		if ref == "local" {
			addr := strings.TrimSpace(config.Dgraph.Addr)
			if addr == "" {
				return nil, fmt.Errorf("graph %q missing dgraph addr", ref)
			}
			targets = append(targets, dgraphGraphTarget{Name: ref, Addr: addr})
			continue
		}
		graph, ok := config.Graphs[ref]
		if !ok {
			return nil, fmt.Errorf("graph %q not found", ref)
		}
		if graphBackend(graph) != "dgraph" {
			continue
		}
		addr := strings.TrimSpace(graph.Addr)
		if addr == "" {
			addr = strings.TrimSpace(config.Dgraph.Addr)
		}
		if addr == "" {
			return nil, fmt.Errorf("graph %q missing dgraph addr", ref)
		}
		targets = append(targets, dgraphGraphTarget{Name: ref, Addr: addr})
	}
	return targets, nil
}
