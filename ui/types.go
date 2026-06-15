package main

import (
	"math"
	"time"

	"github.com/evanmschultz/hylla/internal/ports"
)

// ArtifactDTO is the Wails/JSON wire type for artifact metadata returned by
// App.GetArtifact. It isolates the internal ports.ArtifactMeta shape from
// the frontend binding by providing explicit JSON field tags with camelCase
// wire names compatible with FE binding and ArtifactRow placeholder fallback.
type ArtifactDTO struct {
	// SourceURL is the canonical URL for the artifact's source.
	SourceURL string `json:"sourceURL"`

	// IngestTimestamp is the wall-clock time at which this artifact was
	// ingested, formatted as RFC3339. Empty string if the timestamp is zero.
	IngestTimestamp string `json:"ingestTimestamp"`

	// ContentHash is a content-addressed hash of the artifact's source at
	// ingest time (e.g. a Git commit SHA or a file-content SHA-256).
	ContentHash string `json:"contentHash"`

	// Description is a human-readable description of the artifact. Optional.
	Description string `json:"description"`
}

// GraphNodeDTO is the Wails/JSON wire type for a single graph node returned
// by App.GraphForArtifact. Field names use camelCase JSON tags matching the
// FE GraphNode interface in ui/frontend/src/lib/graph-data.ts.
//
// x and y carry deterministic grid coordinates assigned during mapping;
// storage nodes carry no layout information, so GraphForArtifact places nodes
// on a fixed grid so renderers have stable, non-force-layout positions.
type GraphNodeDTO struct {
	// ID is the node's stable identifier within the artifact.
	ID string `json:"id"`

	// Label is the human-readable display label (Core.ID or Core.Kind).
	// Optional: may be empty for nodes with no useful display text.
	Label string `json:"label,omitempty"`

	// X is the deterministic SVG x-coordinate for this node on a fixed grid.
	X float64 `json:"x"`

	// Y is the deterministic SVG y-coordinate for this node on a fixed grid.
	Y float64 `json:"y"`
}

// GraphEdgeDTO is the Wails/JSON wire type for a graph edge. Field names
// use camelCase JSON tags matching the FE GraphEdge interface.
// No edges are returned by GraphForArtifact in the current slice (edge-read
// is a later drop); this type is declared here to complete the DTO cluster.
type GraphEdgeDTO struct {
	// ID is the edge's stable identifier.
	ID string `json:"id"`

	// Source is the source node id.
	Source string `json:"source"`

	// Target is the target node id.
	Target string `json:"target"`

	// Label is the human-readable edge label (RelationKind). Optional.
	Label string `json:"label,omitempty"`
}

// GraphMetadataDTO is the Wails/JSON wire type for graph window/cap metadata.
// Field names match the FE GraphMetadata interface in graph-data.ts.
type GraphMetadataDTO struct {
	// TotalNodeCount is the total number of nodes in the full graph (before
	// capping). For GraphForArtifact this equals the QueryNodes result length
	// because no cap is applied in the current slice.
	TotalNodeCount int `json:"totalNodeCount"`

	// TotalEdgeCount is the total number of edges in the full graph. Zero in
	// the current slice (edge-read is a later drop).
	TotalEdgeCount int `json:"totalEdgeCount"`

	// ReturnedNodeCount is the number of nodes returned in this view.
	ReturnedNodeCount int `json:"returnedNodeCount"`

	// ReturnedEdgeCount is the number of edges returned in this view. Zero in
	// the current slice.
	ReturnedEdgeCount int `json:"returnedEdgeCount"`
}

// GraphDTO is the Wails/JSON wire type for the full graph data returned by
// App.GraphForArtifact. Its structure exactly matches the FE GraphDTO
// interface in ui/frontend/src/lib/graph-data.ts so Wails JSON marshaling
// produces field names the FE TypeScript consumers can read directly.
type GraphDTO struct {
	// Nodes is the array of graph nodes in this view.
	Nodes []GraphNodeDTO `json:"nodes"`

	// Edges is the array of graph edges. Empty in the current slice;
	// edge-read is a later drop.
	Edges []GraphEdgeDTO `json:"edges"`

	// Metadata carries window/cap state for the returned view.
	Metadata GraphMetadataDTO `json:"metadata"`
}

// graphDTOFromNodes maps a slice of ports.Node to a GraphDTO suitable for
// Wails IPC. Nodes are assigned deterministic grid coordinates in a column-
// major layout within an 800x500 viewBox. No edges are included in the current
// slice (edge-read is deferred to a later drop).
//
// Why deterministic layout: storage nodes carry no x/y positions; the FE
// renderer expects stable coordinates so it can re-render without force-layout.
// A simple column-major grid is the minimum viable stable layout.
func graphDTOFromNodes(nodes []ports.Node) GraphDTO {
	const (
		viewW   = 800.0
		viewH   = 500.0
		padX    = 60.0
		padY    = 60.0
		colSize = 6 // nodes per column
	)

	dtoNodes := make([]GraphNodeDTO, len(nodes))
	for i, n := range nodes {
		col := i / colSize
		row := i % colSize

		// Compute total columns to spread nodes across the viewBox width.
		totalCols := int(math.Ceil(float64(len(nodes)) / float64(colSize)))
		colStep := 0.0
		if totalCols > 1 {
			colStep = (viewW - 2*padX) / float64(totalCols-1)
		}
		rowStep := 0.0
		if colSize > 1 {
			rowStep = (viewH - 2*padY) / float64(colSize-1)
		}

		x := padX + float64(col)*colStep
		y := padY + float64(row)*rowStep

		label := n.Core.Kind
		if n.Core.ID != "" {
			label = n.Core.ID
		}

		dtoNodes[i] = GraphNodeDTO{
			ID:    n.Core.ID,
			Label: label,
			X:     x,
			Y:     y,
		}
	}

	return GraphDTO{
		Nodes: dtoNodes,
		Edges: []GraphEdgeDTO{},
		Metadata: GraphMetadataDTO{
			TotalNodeCount:    len(nodes),
			TotalEdgeCount:    0,
			ReturnedNodeCount: len(nodes),
			ReturnedEdgeCount: 0,
		},
	}
}

// dtoFromMeta converts a ports.ArtifactMeta into an ArtifactDTO suitable for
// Wails/JSON marshaling. Non-zero IngestTimestamp is formatted as RFC3339;
// zero IngestTimestamp is mapped to an empty string so FE binding can treat
// empty as undefined for ArtifactRow's placeholder fallback.
func dtoFromMeta(meta ports.ArtifactMeta) ArtifactDTO {
	dto := ArtifactDTO{
		SourceURL:   meta.SourceURL,
		ContentHash: meta.ContentHash,
		Description: meta.Description,
	}

	if meta.IngestTimestamp.IsZero() {
		dto.IngestTimestamp = ""
	} else {
		dto.IngestTimestamp = meta.IngestTimestamp.Format(time.RFC3339)
	}

	return dto
}
