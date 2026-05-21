// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"strings"

	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	mcpserver "github.com/mark3labs/mcp-go/server"

	"github.com/evanmschultz/hylla/internal/ports"
)

// mcpRuntime captures a constructed MCP server and transport details.
type mcpRuntime struct {
	server     *mcpServer                      // server is the wrapped MCP server.
	mcpSrv     *mcpserver.MCPServer            // mcpSrv is the underlying transport-agnostic MCP server.
	httpServer *mcpserver.StreamableHTTPServer // httpServer handles Streamable HTTP transport.
	listenAddr string                          // listenAddr is the HTTP listen address.
	endpoint   string                          // endpoint is the MCP endpoint path.
}

// buildMCPRuntime constructs the MCP server runtime for the provided options.
func (r *Runner) buildMCPRuntime(ctx context.Context, options mcpOptions, logger ports.Logger) (*mcpRuntime, error) {
	if r == nil {
		return nil, fmt.Errorf("runner is nil")
	}
	if logger == nil {
		logger = r.logger
	}
	config, graphRefs, err := resolveMCPConfigSelection(r.config, options)
	if err != nil {
		return nil, err
	}
	dgraphTargets, err := dgraphTargetsForMCP(config, graphRefs)
	if err != nil {
		return nil, err
	}
	if options.DgraphStart.Enabled {
		if len(dgraphTargets) == 0 {
			return nil, fmt.Errorf("no dgraph graphs available to start")
		}
		if len(dgraphTargets) > 1 && options.DgraphStart.hasOverrides() {
			return nil, fmt.Errorf("dgraph start overrides require a single graph selection")
		}
		for i := range dgraphTargets {
			target := dgraphTargets[i]
			startOptions, err := dgraphDockerOptionsForTarget(target, options.DgraphStart)
			if err != nil {
				return nil, err
			}
			instance, err := startDgraphDocker(ctx, startOptions)
			if err != nil {
				return nil, err
			}
			if options.DgraphStart.hasOverrides() && len(dgraphTargets) == 1 {
				dgraphTargets[i].Addr = instance.Addr
				if target.Name == "local" {
					config.Dgraph.Addr = instance.Addr
				}
				if config.Graphs != nil {
					if graph, ok := config.Graphs[target.Name]; ok {
						graph.Addr = instance.Addr
						config.Graphs[target.Name] = graph
					}
				}
			}
		}
	}
	for _, target := range dgraphTargets {
		if err := runDgraphReachabilityCheck(ctx, target.Addr); err != nil {
			return nil, err
		}
	}
	defaultAddr, err := resolveDefaultDgraphAddr(config)
	if err != nil {
		return nil, err
	}
	storage := r.storage
	if strings.TrimSpace(defaultAddr) != "" && strings.TrimSpace(defaultAddr) != strings.TrimSpace(r.config.Dgraph.Addr) {
		storage, err = dgraphstore.NewStorage(defaultAddr, r.schema)
		if err != nil {
			return nil, err
		}
	}
	if defaultAddr != "" {
		config.Dgraph.Addr = defaultAddr
	}
	server, err := newMCPServer(logger, storage, config, r.schema, r.options)
	if err != nil {
		return nil, err
	}
	httpServer, mcpSrv, listenAddr, endpoint, err := server.streamableHTTPServer(options)
	if err != nil {
		return nil, err
	}
	return &mcpRuntime{
		server:     server,
		mcpSrv:     mcpSrv,
		httpServer: httpServer,
		listenAddr: listenAddr,
		endpoint:   endpoint,
	}, nil
}
