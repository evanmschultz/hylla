package mcp

import (
	"context"
	"errors"
	"fmt"

	sdkmcp "github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/ports"
)

// nodeView is the MCP-facing projection of a ports.Node. It is a flattened,
// JSON-friendly subset of the universal NodeCore predicates — the fields an MCP
// client needs to understand a node without the storage-internal version /
// locator machinery. Keeping a dedicated view type (rather than serializing
// ports.Node directly) decouples the tool wire shape from the storage DTO so
// the two can evolve independently.
type nodeView struct {
	// ID is the node's stable identifier within the artifact.
	ID string `json:"id"`
	// Kind is the language-neutral node-kind discriminant.
	Kind string `json:"kind"`
	// Summary is the enrichment summary, if any.
	Summary string `json:"summary,omitempty"`
	// Language is the node_language tag, if any.
	Language string `json:"language,omitempty"`
	// FilePath is the file containing this node's source region, if any.
	FilePath string `json:"file_path,omitempty"`
}

// newNodeView projects a ports.Node into its MCP wire view.
func newNodeView(n ports.Node) nodeView {
	return nodeView{
		ID:       n.Core.ID,
		Kind:     n.Core.Kind,
		Summary:  n.Core.Summary,
		Language: n.Core.Language,
		FilePath: n.Core.FilePath,
	}
}

// queryNodesInput is the typed input for the hylla_query_nodes tool. It embeds
// the mandatory scope gate and adds the optional query refinements that map
// onto ports.NodeQuery.
type queryNodesInput struct {
	scope
	// Kind optionally filters results to a single node kind. Empty means no
	// kind filter within the scoped artifact/branch.
	Kind string `json:"kind,omitempty" jsonschema:"optional node-kind filter (e.g. code.Block)"`
	// Limit optionally caps the number of returned nodes. Zero means the
	// adapter default applies.
	Limit int `json:"limit,omitempty" jsonschema:"optional maximum number of nodes to return"`
}

// queryNodesOutput is the structured output for the hylla_query_nodes tool.
type queryNodesOutput struct {
	// Nodes are the matching nodes, scoped to the requested artifact/branch.
	Nodes []nodeView `json:"nodes"`
}

// handleQueryNodes serves hylla_query_nodes. It enforces the scope gate, maps
// the input onto a ports.NodeQuery, delegates to StoragePort.QueryNodes, and
// projects the results into the MCP wire shape.
func (s *Server) handleQueryNodes(
	ctx context.Context,
	_ *sdkmcp.CallToolRequest,
	in queryNodesInput,
) (*sdkmcp.CallToolResult, queryNodesOutput, error) {
	if err := in.validate(); err != nil {
		return nil, queryNodesOutput{}, err
	}

	nodes, err := s.storage.QueryNodes(ctx, ports.NodeQuery{
		ArtifactRef: in.ref(),
		Kind:        in.Kind,
		Limit:       in.Limit,
	})
	if err != nil {
		return nil, queryNodesOutput{}, fmt.Errorf("mcp: hylla_query_nodes: %w", err)
	}

	views := make([]nodeView, 0, len(nodes))
	for _, n := range nodes {
		views = append(views, newNodeView(n))
	}
	return nil, queryNodesOutput{Nodes: views}, nil
}

// readNodeInput is the typed input for the hylla_read_node tool. It embeds the
// mandatory scope gate plus the node id to read.
type readNodeInput struct {
	scope
	// ID is the node identifier to read within the scoped artifact/branch.
	ID string `json:"id" jsonschema:"the node id to read (required)"`
}

// readNodeOutput is the structured output for the hylla_read_node tool.
type readNodeOutput struct {
	// Node is the resolved node projection.
	Node nodeView `json:"node"`
}

// handleReadNode serves hylla_read_node. It enforces the scope gate, requires a
// non-empty id, delegates to StoragePort.ReadNode, and surfaces a not-found
// miss as an explicit error rather than an empty node.
func (s *Server) handleReadNode(
	ctx context.Context,
	_ *sdkmcp.CallToolRequest,
	in readNodeInput,
) (*sdkmcp.CallToolResult, readNodeOutput, error) {
	if err := in.validate(); err != nil {
		return nil, readNodeOutput{}, err
	}
	if in.ID == "" {
		return nil, readNodeOutput{}, fmt.Errorf("mcp: hylla_read_node: id is required")
	}

	node, err := s.storage.ReadNode(ctx, in.ref(), in.ID)
	if err != nil {
		if errors.Is(err, ports.ErrArtifactNotFound) {
			return nil, readNodeOutput{}, fmt.Errorf("mcp: hylla_read_node: node %q not found in scope: %w", in.ID, err)
		}
		return nil, readNodeOutput{}, fmt.Errorf("mcp: hylla_read_node: %w", err)
	}
	return nil, readNodeOutput{Node: newNodeView(node)}, nil
}

// readArtifactInput is the typed input for the hylla_read_artifact tool. The
// scope gate is the entire input — an artifact read is fully identified by its
// (artifact_id, branch).
type readArtifactInput struct {
	scope
}

// readArtifactOutput is the structured output for the hylla_read_artifact tool.
type readArtifactOutput struct {
	// SourceURL is the artifact's canonical source URL.
	SourceURL string `json:"source_url,omitempty"`
	// ContentHash is the content-addressed hash at ingest time.
	ContentHash string `json:"content_hash,omitempty"`
	// Description is the human-readable artifact description.
	Description string `json:"description,omitempty"`
}

// handleReadArtifact serves hylla_read_artifact. It enforces the scope gate,
// delegates to StoragePort.ReadArtifact, and surfaces a not-found miss as an
// explicit error rather than an empty metadata record.
func (s *Server) handleReadArtifact(
	ctx context.Context,
	_ *sdkmcp.CallToolRequest,
	in readArtifactInput,
) (*sdkmcp.CallToolResult, readArtifactOutput, error) {
	if err := in.validate(); err != nil {
		return nil, readArtifactOutput{}, err
	}

	meta, err := s.storage.ReadArtifact(ctx, in.ref())
	if err != nil {
		if errors.Is(err, ports.ErrArtifactNotFound) {
			return nil, readArtifactOutput{}, fmt.Errorf("mcp: hylla_read_artifact: artifact not found in scope: %w", err)
		}
		return nil, readArtifactOutput{}, fmt.Errorf("mcp: hylla_read_artifact: %w", err)
	}
	return nil, readArtifactOutput{
		SourceURL:   meta.SourceURL,
		ContentHash: meta.ContentHash,
		Description: meta.Description,
	}, nil
}
