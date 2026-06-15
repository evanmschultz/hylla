// Package mcp exposes Hylla's graph as a Model Context Protocol (MCP) server,
// making the ingested knowledge graph queryable from any MCP client (e.g. an
// LLM coding agent). It is a thin READ-only adapter over the hexagonal
// ports.StoragePort boundary: tool handlers translate MCP tool calls into
// StoragePort method calls and map the typed results back into MCP tool output.
//
// This package is a LIBRARY: it wires the MCP server but does NOT register a
// cmd/hylla subcommand. CLI wiring is a deliberately separate follow-up slice.
//
// Three READ tools are exposed, all of them scope-gated per SPEC §1.1.16: every
// tool input REQUIRES a non-empty artifact_id and branch, and an unscoped call
// is rejected with an explicit error rather than silently widening the query.
// This mirrors the fail-loud scope-gate invariant the StoragePort itself
// enforces — Hylla never answers a query that omits its (artifact_id, branch)
// scope.
//
// Authoritative refs: SPEC §1.1.16 (scope-gate invariant), §2.10 (StoragePort
// contract), §1.1.5 (hexagonal architecture).
package mcp

import (
	"context"
	"fmt"

	sdkmcp "github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// serverName is the MCP implementation name advertised to connecting clients.
const serverName = "hylla"

// serverVersion is the MCP implementation version advertised to clients. It is
// the protocol-surface version of this server, distinct from any build version.
const serverVersion = "0.1.0"

// Server is the Hylla MCP query server. It wraps a ports.StoragePort and
// exposes READ tools over it. The zero value is not usable; construct via
// NewServer so the StoragePort dependency is injected.
//
// Server holds no MCP transport state itself: Run binds a transport per call,
// so a single Server can be reused. All tool handlers are pure functions of
// (input, StoragePort) and carry no mutable Server state beyond the injected
// port, keeping them concurrency-safe per SPEC §1.1.17.
type Server struct {
	// storage is the injected hexagonal storage boundary. All READ tools
	// delegate to it; the Server never talks to a concrete backend directly.
	storage ports.StoragePort
}

// NewServer constructs a Hylla MCP Server backed by the given StoragePort.
//
// It returns an error when storage is nil: a Server without a backing store
// could only answer every query with a failure, so we reject the degenerate
// construction up front rather than deferring the failure to every tool call
// (fail-loud per SPEC §2.10).
func NewServer(storage ports.StoragePort) (*Server, error) {
	if storage == nil {
		return nil, fmt.Errorf("mcp: NewServer: storage must not be nil")
	}
	return &Server{storage: storage}, nil
}

// Run builds the underlying MCP server with all READ tools registered and
// serves it over the given transport until the client disconnects or ctx is
// cancelled. It is the entry point a host (e.g. a future CLI subcommand) calls
// to expose Hylla over stdio.
//
// The transport is supplied by the caller (e.g. *sdkmcp.StdioTransport) so this
// package stays decoupled from any specific wire surface.
func (s *Server) Run(ctx context.Context, transport sdkmcp.Transport) error {
	srv := s.build()
	if err := srv.Run(ctx, transport); err != nil {
		return fmt.Errorf("mcp: Run: %w", err)
	}
	return nil
}

// build assembles the underlying *sdkmcp.Server and registers every READ tool
// against it. It is separated from Run so tests can register tools without
// binding a transport, and so the tool wiring lives in exactly one place.
func (s *Server) build() *sdkmcp.Server {
	srv := sdkmcp.NewServer(&sdkmcp.Implementation{
		Name:    serverName,
		Version: serverVersion,
	}, nil)

	sdkmcp.AddTool(srv, &sdkmcp.Tool{
		Name: "hylla_query_nodes",
		Description: "Query graph nodes scoped to a specific artifact and branch. " +
			"Requires artifact_id and branch; optional kind filter and limit.",
	}, s.handleQueryNodes)

	sdkmcp.AddTool(srv, &sdkmcp.Tool{
		Name: "hylla_read_node",
		Description: "Read a single graph node by id, scoped to a specific " +
			"artifact and branch. Requires artifact_id, branch, and id.",
	}, s.handleReadNode)

	sdkmcp.AddTool(srv, &sdkmcp.Tool{
		Name: "hylla_read_artifact",
		Description: "Read artifact metadata scoped to a specific artifact and " +
			"branch. Requires artifact_id and branch.",
	}, s.handleReadArtifact)

	return srv
}

// scope is the embedded scope-gate carried by every tool input. Per SPEC
// §1.1.16 the (artifact_id, branch) pair is mandatory on every query: a tool
// call that omits either field is refused before any StoragePort access.
type scope struct {
	// ArtifactID is the artifact scope. Must be non-empty.
	ArtifactID string `json:"artifact_id" jsonschema:"the artifact identifier to scope the query to (required)"`

	// Branch is the branch scope. Must be non-empty.
	Branch string `json:"branch" jsonschema:"the branch to scope the query to (required)"`
}

// validate enforces the scope-gate. It returns an error naming the missing
// field so the caller learns exactly why an unscoped call was rejected, rather
// than receiving an empty result that masks the omission.
func (s scope) validate() error {
	if s.ArtifactID == "" {
		return fmt.Errorf("mcp: artifact_id is required (unscoped queries are refused)")
	}
	if s.Branch == "" {
		return fmt.Errorf("mcp: branch is required (unscoped queries are refused)")
	}
	return nil
}

// ref builds the core.ArtifactRef for this scope. Only call after validate.
func (s scope) ref() core.ArtifactRef {
	return core.ArtifactRef{ArtifactID: s.ArtifactID, Branch: s.Branch}
}
