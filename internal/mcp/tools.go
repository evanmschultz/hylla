package mcp

import (
	"context"
	"errors"
	"fmt"

	sdkmcp "github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/core"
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

// edgeView is the MCP-facing projection of a ports.Edge. It is a flattened,
// JSON-friendly subset of the §4.1 edge predicates — the fields an MCP client
// needs to traverse the graph (source, target, relation, derivation trust)
// without the storage-internal version machinery. A dedicated view type keeps
// the tool wire shape decoupled from the storage DTO.
type edgeView struct {
	// Source is the source node id of this directed edge.
	Source string `json:"source"`
	// Target is the target node id of this directed edge.
	Target string `json:"target"`
	// RelationKind is the semantic class of this edge (e.g. "implements").
	RelationKind string `json:"relation_kind"`
	// ConfidenceTier is the derivation trust tier (EXTRACTED/INFERRED/AMBIGUOUS).
	ConfidenceTier string `json:"confidence_tier,omitempty"`
}

// newEdgeView projects a ports.Edge into its MCP wire view.
func newEdgeView(e ports.Edge) edgeView {
	return edgeView{
		Source:         e.SourceNodeID,
		Target:         e.TargetNodeID,
		RelationKind:   e.RelationKind,
		ConfidenceTier: string(e.ConfidenceTier),
	}
}

// neighborsInput is the typed input for the hylla_neighbors tool. It embeds the
// mandatory scope gate plus the node id to traverse from and the direction of
// traversal. Per SPEC §1.1.16 the (artifact_id, branch) scope is required; an
// unscoped traversal is refused.
type neighborsInput struct {
	scope
	// NodeID is the node to find incident edges for within the scope. Required.
	NodeID string `json:"node_id" jsonschema:"the node id to find neighbors of (required)"`
	// Direction selects which incident edges to return: "out" (edges where
	// node_id is the source), "in" (edges where node_id is the target), or
	// "both" (the union). Empty defaults to "both".
	Direction string `json:"direction,omitempty" jsonschema:"traversal direction: out, in, or both (default both)"`
}

// neighborsOutput is the structured output for the hylla_neighbors tool. It
// carries the incident edges plus the de-duplicated neighbor node ids reachable
// across those edges, so a client can both inspect the relationships and pivot
// to the adjacent nodes in one call.
type neighborsOutput struct {
	// Edges are the edges incident to the queried node in the requested
	// direction, scoped to the artifact/branch.
	Edges []edgeView `json:"edges"`
	// NeighborIDs are the de-duplicated ids of the nodes on the far end of the
	// incident edges (the source-or-target that is NOT the queried node).
	NeighborIDs []string `json:"neighbor_ids"`
}

// handleNeighbors serves hylla_neighbors. It enforces the scope gate, requires a
// non-empty node_id, validates the direction, then issues one or two scoped
// StoragePort.QueryEdges calls (outgoing edges filter by SourceNodeID; incoming
// edges filter by TargetNodeID) and projects the union into the MCP wire shape.
// The traversal is fully scope-gated per SPEC §1.1.16: artifact_id and branch
// are required and an unscoped call is refused before any storage access.
func (s *Server) handleNeighbors(
	ctx context.Context,
	_ *sdkmcp.CallToolRequest,
	in neighborsInput,
) (*sdkmcp.CallToolResult, neighborsOutput, error) {
	if err := in.validate(); err != nil {
		return nil, neighborsOutput{}, err
	}
	if in.NodeID == "" {
		return nil, neighborsOutput{}, fmt.Errorf("mcp: hylla_neighbors: node_id is required")
	}

	edges, neighborIDs, err := s.oneHop(ctx, in.ref(), in.NodeID, in.Direction)
	if err != nil {
		return nil, neighborsOutput{}, fmt.Errorf("mcp: hylla_neighbors: %w", err)
	}

	views := make([]edgeView, 0, len(edges))
	for _, e := range edges {
		views = append(views, newEdgeView(e))
	}
	return nil, neighborsOutput{Edges: views, NeighborIDs: neighborIDs}, nil
}

// oneHop returns the edges incident to nodeID within ref in the requested
// direction ("out" filters by SourceNodeID, "in" by TargetNodeID, "both" /
// empty unions both), plus the de-duplicated ids of the nodes on the far end of
// those edges (the source-or-target that is NOT nodeID). It is the behavior-
// preserving extraction of the per-hop traversal that handleNeighbors performed
// inline, so the bounded-neighborhood BFS (neighborhoodScopeQuery) can reuse the
// EXACT same one-hop semantics rather than re-deriving them.
//
// An invalid direction is rejected loud; a storage error bubbles wrapped. ctx
// cancellation is honoured via the underlying QueryEdges calls.
func (s *Server) oneHop(
	ctx context.Context,
	ref core.ArtifactRef,
	nodeID string,
	direction string,
) ([]ports.Edge, []string, error) {
	if direction == "" {
		direction = "both"
	}
	wantOut := direction == "out" || direction == "both"
	wantIn := direction == "in" || direction == "both"
	if !wantOut && !wantIn {
		return nil, nil, fmt.Errorf("invalid direction %q (want out, in, or both)", direction)
	}

	edges := make([]ports.Edge, 0)
	neighborSet := make(map[string]struct{})
	neighborIDs := make([]string, 0)
	addNeighbor := func(id string) {
		if id == "" || id == nodeID {
			return
		}
		if _, seen := neighborSet[id]; seen {
			return
		}
		neighborSet[id] = struct{}{}
		neighborIDs = append(neighborIDs, id)
	}

	if wantOut {
		got, err := s.storage.QueryEdges(ctx, ports.EdgeQuery{
			ArtifactRef:  ref,
			SourceNodeID: nodeID,
		})
		if err != nil {
			return nil, nil, err
		}
		for _, e := range got {
			edges = append(edges, e)
			addNeighbor(e.TargetNodeID)
		}
	}
	if wantIn {
		got, err := s.storage.QueryEdges(ctx, ports.EdgeQuery{
			ArtifactRef:  ref,
			TargetNodeID: nodeID,
		})
		if err != nil {
			return nil, nil, err
		}
		for _, e := range got {
			edges = append(edges, e)
			addNeighbor(e.SourceNodeID)
		}
	}

	return edges, neighborIDs, nil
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
