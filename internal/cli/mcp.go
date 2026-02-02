// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"flag"
	"fmt"
	"io"
	"os"
	"strings"

	mcpserver "github.com/mark3labs/mcp-go/server"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// mcpOptions captures configuration for the MCP subcommand.
type mcpOptions struct {
	Transport    string // Transport selects the MCP transport (stdio|streamablehttp).
	ListenAddr   string // ListenAddr is the HTTP listen address for Streamable HTTP.
	EndpointPath string // EndpointPath is the HTTP path for the MCP endpoint.
}

// runMCP starts the MCP server for the current process.
func (r *Runner) runMCP(ctx context.Context, args []string) error {
	if r == nil {
		return fmt.Errorf("runner is nil")
	}
	options, err := parseMCPArgs(args)
	if err != nil {
		return err
	}
	server, err := newMCPServer(r.logger, r.storage, r.config, r.schema, r.options)
	if err != nil {
		return err
	}
	return server.serve(ctx, options)
}

// parseMCPArgs parses flags for the MCP subcommand.
func parseMCPArgs(args []string) (mcpOptions, error) {
	var options mcpOptions
	fs := flag.NewFlagSet("mcp", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	defaultTransport := strings.TrimSpace(os.Getenv("MCP_TRANSPORT"))
	if defaultTransport == "" {
		defaultTransport = "stdio"
	}
	fs.StringVar(&options.Transport, "transport", defaultTransport, "MCP transport (stdio|streamablehttp)")
	fs.StringVar(&options.ListenAddr, "listen", ":8080", "Streamable HTTP listen address")
	fs.StringVar(&options.EndpointPath, "endpoint", "/mcp", "Streamable HTTP endpoint path")
	if err := fs.Parse(args); err != nil {
		return mcpOptions{}, err
	}
	return options, nil
}

// mcpServer wires MCP tools to Hylla services.
type mcpServer struct {
	logger   ports.Logger      // logger reports MCP lifecycle events.
	storage  ports.StoragePort // storage is the default Dgraph storage port.
	config   core.Config       // config holds the resolved configuration.
	schema   string            // schema caches the Dgraph schema text.
	registry *graphRegistry    // registry resolves graph refs to backends.
	tasks    *taskManager      // tasks tracks in-flight ingest jobs.
	guard    guardrails        // guard enforces query guardrails.
	options  GlobalOptions     // options preserve CLI overrides for refresh.
}

// newMCPServer constructs an MCP server for Hylla.
func newMCPServer(logger ports.Logger, storage ports.StoragePort, config core.Config, schema string, options GlobalOptions) (*mcpServer, error) {
	registry, err := newGraphRegistry(logger, config, schema, storage)
	if err != nil {
		return nil, err
	}
	return &mcpServer{
		logger:   logger,
		storage:  storage,
		config:   config,
		schema:   schema,
		registry: registry,
		tasks:    newTaskManager(logger),
		guard:    newGuardrails(),
		options:  options,
	}, nil
}

// serve starts the MCP server using the requested transport.
func (s *mcpServer) serve(ctx context.Context, options mcpOptions) error {
	if s == nil {
		return fmt.Errorf("mcp server is nil")
	}
	mcpSrv := mcpserver.NewMCPServer("Hylla", "dev",
		mcpserver.WithToolCapabilities(true),
		mcpserver.WithRecovery(),
	)
	s.registerTools(mcpSrv)

	transport := strings.TrimSpace(strings.ToLower(options.Transport))
	switch transport {
	case "", "stdio":
		return mcpserver.ServeStdio(mcpSrv)
	case "streamablehttp":
		httpServer := mcpserver.NewStreamableHTTPServer(mcpSrv,
			mcpserver.WithEndpointPath(strings.TrimSpace(options.EndpointPath)),
		)
		return httpServer.Start(strings.TrimSpace(options.ListenAddr))
	default:
		return fmt.Errorf("unknown MCP transport %q", options.Transport)
	}
}
