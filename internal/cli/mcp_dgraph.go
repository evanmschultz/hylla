// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// resolveDefaultDgraphAddr resolves the Dgraph address for the MCP default graph.
func resolveDefaultDgraphAddr(config core.Config) (string, error) {
	defaultRef := strings.TrimSpace(config.MCP.DefaultGraph)
	if defaultRef == "" || defaultRef == "local" {
		return strings.TrimSpace(config.Dgraph.Addr), nil
	}
	if config.Graphs == nil {
		return "", fmt.Errorf("default graph %q not found", defaultRef)
	}
	graph, ok := config.Graphs[defaultRef]
	if !ok {
		return "", fmt.Errorf("default graph %q not found", defaultRef)
	}
	if graphBackend(graph) != "dgraph" {
		return "", nil
	}
	addr := strings.TrimSpace(graph.Addr)
	if addr == "" {
		addr = strings.TrimSpace(config.Dgraph.Addr)
	}
	if addr == "" {
		return "", fmt.Errorf("default graph %q missing dgraph addr", defaultRef)
	}
	return addr, nil
}
