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
// use camelCase JSON tags matching the FE GraphEdge interface in graph-data.ts.
// GraphForArtifact populates this slice from StoragePort.QueryEdges results.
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

	// TotalEdgeCount is the total number of edges in the full graph (before
	// capping). For GraphForArtifact this equals the QueryEdges result length
	// because no cap is applied.
	TotalEdgeCount int `json:"totalEdgeCount"`

	// ReturnedNodeCount is the number of nodes returned in this view.
	ReturnedNodeCount int `json:"returnedNodeCount"`

	// ReturnedEdgeCount is the number of edges returned in this view.
	ReturnedEdgeCount int `json:"returnedEdgeCount"`
}

// GraphDTO is the Wails/JSON wire type for the full graph data returned by
// App.GraphForArtifact. Its structure exactly matches the FE GraphDTO
// interface in ui/frontend/src/lib/graph-data.ts so Wails JSON marshaling
// produces field names the FE TypeScript consumers can read directly.
type GraphDTO struct {
	// Nodes is the array of graph nodes in this view.
	Nodes []GraphNodeDTO `json:"nodes"`

	// Edges is the array of graph edges returned by QueryEdges for this artifact.
	Edges []GraphEdgeDTO `json:"edges"`

	// Metadata carries window/cap state for the returned view.
	Metadata GraphMetadataDTO `json:"metadata"`
}

// graphDTOFromNodesAndEdges maps slices of ports.Node and ports.Edge to a
// GraphDTO suitable for Wails IPC. Nodes are assigned deterministic grid
// coordinates in a column-major layout within an 800x500 viewBox. Edges are
// mapped to GraphEdgeDTO using SourceNodeID, TargetNodeID, and RelationKind.
//
// Why deterministic layout: storage nodes carry no x/y positions; the FE
// renderer expects stable coordinates so it can re-render without force-layout.
// A simple column-major grid is the minimum viable stable layout.
//
// Edge ID: the storage Edge type carries no standalone ID field (identity is
// expressed by the (ArtifactRef, SourceNodeID, TargetNodeID, RelationKind,
// AlgoProvenance) tuple per SPEC §4.1). The DTO synthesises a stable string ID
// by concatenating source+target+relation so the FE can key on it without
// storing a separate opaque identifier.
func graphDTOFromNodesAndEdges(nodes []ports.Node, edges []ports.Edge) GraphDTO {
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

	dtoEdges := make([]GraphEdgeDTO, len(edges))
	for i, e := range edges {
		// Synthesise a stable edge ID from all five identity components per
		// SPEC §4.1: (ArtifactRef, SourceNodeID, TargetNodeID, RelationKind,
		// AlgoProvenance). AlgoProvenance is intentionally included so that two
		// edges sharing (src, tgt, rel) but differing only in AlgoProvenance
		// produce distinct IDs — without it the FE SolidJS key would collide
		// and silently drop the second edge from renders.
		//
		// Separator "::" is chosen because it is unlikely to appear in any
		// component field (node IDs, relation kinds, provenance strings) and
		// avoids the ambiguity of the previous single-char separator mix.
		edgeID := e.SourceNodeID + "::" + e.TargetNodeID + "::" + e.RelationKind + "::" + e.AlgoProvenance
		dtoEdges[i] = GraphEdgeDTO{
			ID:     edgeID,
			Source: e.SourceNodeID,
			Target: e.TargetNodeID,
			Label:  e.RelationKind,
		}
	}

	return GraphDTO{
		Nodes: dtoNodes,
		Edges: dtoEdges,
		Metadata: GraphMetadataDTO{
			TotalNodeCount:    len(nodes),
			TotalEdgeCount:    len(edges),
			ReturnedNodeCount: len(nodes),
			ReturnedEdgeCount: len(edges),
		},
	}
}

// SearchResultDTO is the Wails/JSON wire type for a single search result
// returned by App.SearchNodes. It isolates the internal ports.Node shape from
// the frontend binding by providing explicit JSON field tags with camelCase
// wire names compatible with the FE SearchResultRow component.
type SearchResultDTO struct {
	// Id is the node's stable identifier within the artifact.
	Id string `json:"id"`

	// Title is the human-readable display name of the result (node Core.ID).
	Title string `json:"title"`

	// Source is the artifact identifier the node belongs to, in
	// "artifactID@branch" form — compatible with ArtifactRef.String and the
	// FE SearchResultRow source prop.
	Source string `json:"source"`

	// Kind is the node kind discriminant (e.g. "code.Function", "doc.Section").
	Kind string `json:"kind"`

	// Score is the result relevance score. For substring-filtered results a
	// fixed value of 1.0 is returned; future drops may assign real scores.
	Score float64 `json:"score"`

	// Summary is the LLM-generated or structurally-derived node summary.
	// May be empty for structural-only nodes.
	Summary string `json:"summary"`
}

// searchResultDTOFromNode maps a ports.Node to a SearchResultDTO for Wails IPC.
// Source is constructed as "ArtifactID@Branch" to match core.ArtifactRef.String.
// Score is fixed at 1.0 for all substring-matched results; future drops with
// vector scoring will replace this with a computed value.
func searchResultDTOFromNode(n ports.Node) SearchResultDTO {
	source := n.Core.ArtifactRef.ArtifactID
	if n.Core.ArtifactRef.Branch != "" {
		source = source + "@" + n.Core.ArtifactRef.Branch
	}
	return SearchResultDTO{
		Id:      n.Core.ID,
		Title:   n.Core.ID,
		Source:  source,
		Kind:    n.Core.Kind,
		Score:   1.0,
		Summary: n.Core.Summary,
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
