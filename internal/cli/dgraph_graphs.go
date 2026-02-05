// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"sort"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// dgraphGraphTarget captures a Dgraph-backed graph selection.
type dgraphGraphTarget struct {
	Name string // Name is the graph registry key.
	Addr string // Addr is the Dgraph gRPC address.
}

// listDgraphGraphTargets resolves Dgraph graph targets from config and requested refs.
func listDgraphGraphTargets(config core.Config, refs []string) ([]dgraphGraphTarget, error) {
	if len(refs) == 0 {
		return allDgraphGraphTargets(config)
	}
	seen := map[string]struct{}{}
	targets := make([]dgraphGraphTarget, 0, len(refs))
	for _, ref := range refs {
		ref = strings.TrimSpace(ref)
		if ref == "" {
			continue
		}
		if _, ok := seen[ref]; ok {
			continue
		}
		seen[ref] = struct{}{}
		addr, err := resolveGraphDgraphAddr(config, ref)
		if err != nil {
			return nil, err
		}
		targets = append(targets, dgraphGraphTarget{Name: ref, Addr: addr})
	}
	return targets, nil
}

// allDgraphGraphTargets returns all Dgraph graph entries from config.
func allDgraphGraphTargets(config core.Config) ([]dgraphGraphTarget, error) {
	targets := make([]dgraphGraphTarget, 0)
	for name, graph := range config.Graphs {
		if graphBackend(graph) != "dgraph" {
			continue
		}
		addr := strings.TrimSpace(graph.Addr)
		if addr == "" {
			addr = strings.TrimSpace(config.Dgraph.Addr)
		}
		if addr == "" {
			return nil, fmt.Errorf("graph %q missing dgraph addr", name)
		}
		targets = append(targets, dgraphGraphTarget{Name: name, Addr: addr})
	}
	if len(targets) == 0 {
		addr := strings.TrimSpace(config.Dgraph.Addr)
		if addr == "" {
			return nil, fmt.Errorf("dgraph address is empty")
		}
		targets = append(targets, dgraphGraphTarget{Name: "local", Addr: addr})
	}
	sort.Slice(targets, func(i, j int) bool {
		return targets[i].Name < targets[j].Name
	})
	return targets, nil
}

// graphBackend resolves the backend type for a graph config.
func graphBackend(graph core.GraphConfig) string {
	backend := strings.TrimSpace(graph.Backend)
	if backend == "" {
		if strings.TrimSpace(graph.BaseURL) != "" {
			backend = "hylla"
		} else {
			backend = "dgraph"
		}
	}
	return backend
}
