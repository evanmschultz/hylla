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
//
// Kind and Summary are populated in graphDTOFromNodesAndEdges so the FE can
// colour nodes by kind and show summaries in tooltips without a round-trip
// NodeDetail call.
type GraphNodeDTO struct {
	// ID is the node's stable identifier within the artifact.
	ID string `json:"id"`

	// Label is the human-readable display label (Core.ID or Core.Kind).
	// Optional: may be empty for nodes with no useful display text.
	Label string `json:"label,omitempty"`

	// Kind is the node-kind discriminant (e.g. "code.Function", "concept.Concept").
	// Populated from NodeCore.Kind so the FE renderer can colour by kind without
	// a follow-up NodeDetail call.
	Kind string `json:"kind,omitempty"`

	// Summary is the LLM-generated or structurally-derived node summary.
	// Optional: may be empty for structural-only nodes.
	Summary string `json:"summary,omitempty"`

	// EnrichmentStatus is the node's enrichment lifecycle status (e.g.
	// "enriched", "enrichment_ineligible", or empty for pending). Populated
	// from NodeCore.EnrichmentStatus so the FE canvas can visually dim nodes
	// that are not yet enriched without a follow-up NodeDetail call.
	EnrichmentStatus string `json:"enrichmentStatus,omitempty"`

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
			ID:               n.Core.ID,
			Label:            label,
			Kind:             n.Core.Kind,
			Summary:          n.Core.Summary,
			EnrichmentStatus: n.Core.EnrichmentStatus,
			X:                x,
			Y:                y,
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

// NodeDetailDTO is the Wails/JSON wire type for a single node's full detail,
// returned by App.NodeDetail. It exposes the universal NodeCore fields plus
// concept-specific slug and domain so the FE can render a rich node panel
// without a second request.
//
// ConceptSlug and ConceptDomain are empty for non-concept nodes; the FE
// should gate on Kind prefix "concept." before rendering concept-specific UI.
type NodeDetailDTO struct {
	// Id is the node's stable identifier within the artifact.
	Id string `json:"id"`

	// Kind is the node-kind discriminant (e.g. "code.Function", "concept.Concept").
	Kind string `json:"kind"`

	// Summary is the LLM-generated or structurally-derived node summary.
	// May be empty for structural-only nodes.
	Summary string `json:"summary"`

	// Content is the raw or extracted text content for this node.
	// May be empty for concept and paper nodes.
	Content string `json:"content"`

	// Docstring is the documentation comment extracted for code nodes.
	// Empty for non-code node families.
	Docstring string `json:"docstring"`

	// Provenance identifies the algorithm that produced this node's enrichment
	// data. Format: "<algo-name>@<model-id>@<prompt-version>" for LLM-driven
	// algorithms; "human-curated" for human overrides.
	Provenance string `json:"provenance"`

	// EnrichmentStatus is the lifecycle status of enrichment for this node.
	// Values: "enriched", "enrichment_ineligible". Per §4.1.1.
	// May be empty for nodes not yet processed by the enrichment pipeline.
	EnrichmentStatus string `json:"enrichmentStatus"`

	// ConceptSlug is the URL-safe canonical identifier for this concept node.
	// Empty for non-concept nodes (Kind prefix != "concept.").
	ConceptSlug string `json:"conceptSlug,omitempty"`

	// ConceptDomain is the domain hierarchy path for this concept node,
	// e.g. "biology/molecular-biology/protein-folding".
	// Empty for non-concept nodes (Kind prefix != "concept.").
	ConceptDomain string `json:"conceptDomain,omitempty"`
}

// DriftFindingDTO is the Wails/JSON wire type for a single cross-surface
// dependency drift finding returned by App.DriftForArtifact. It surfaces the
// manifest-vs-lock discrepancy so the FE can render the vuln JOIN view.
//
// This is Hylla's cross-surface JOIN differentiator: a vulnerability that only
// appears when joining manifest dep nodes against lock dep nodes — invisible to
// per-surface analysis — is surfaced here as a concrete, queryable finding.
type DriftFindingDTO struct {
	// Module is the canonical module path or package name for the dependency
	// that drifted (e.g. "github.com/foo/bar"). Mirrors ports.DriftFinding.Module.
	Module string `json:"module"`

	// Ecosystem is the package ecosystem this module belongs to
	// (e.g. "go", "npm"). Mirrors ports.DriftFinding.Ecosystem.
	Ecosystem string `json:"ecosystem"`

	// ManifestVersion is the version string observed on the manifest surface.
	// Empty string means the module is absent from the manifest (orphan-lock case).
	ManifestVersion string `json:"manifestVersion"`

	// LockVersion is the version string observed on the lock surface.
	// Empty string means the module is absent from the lockfile (missing-lock case).
	LockVersion string `json:"lockVersion"`

	// Kind classifies the discrepancy: one of "version-mismatch",
	// "missing-lock", or "orphan-lock". Mirrors ports.DriftKind.
	Kind string `json:"kind"`
}

// driftFindingDTOFromFinding maps a ports.DriftFinding to a DriftFindingDTO for
// Wails IPC. All fields are copied verbatim; DriftKind is converted to string
// since the FE does not need the Go type.
func driftFindingDTOFromFinding(f ports.DriftFinding) DriftFindingDTO {
	return DriftFindingDTO{
		Module:          f.Module,
		Ecosystem:       f.Ecosystem,
		ManifestVersion: f.ManifestVersion,
		LockVersion:     f.LockVersion,
		Kind:            string(f.Kind),
	}
}

// nodeDetailDTOFromNode maps a ports.Node to a NodeDetailDTO for Wails IPC.
// ConceptSlug and ConceptDomain are populated only when node.ConceptExt is
// non-nil (i.e. the node's Kind starts with "concept."). All other fields
// are taken from NodeCore unconditionally. EnrichmentStatus is forwarded from
// NodeCore.EnrichmentStatus so the FE can display enrichment lifecycle state.
func nodeDetailDTOFromNode(n ports.Node) NodeDetailDTO {
	dto := NodeDetailDTO{
		Id:               n.Core.ID,
		Kind:             n.Core.Kind,
		Summary:          n.Core.Summary,
		Content:          n.Core.Content,
		Docstring:        n.Core.Docstring,
		Provenance:       n.Core.EnrichmentAlgoProvenance,
		EnrichmentStatus: n.Core.EnrichmentStatus,
	}
	if n.ConceptExt != nil {
		dto.ConceptSlug = n.ConceptExt.Slug
		dto.ConceptDomain = n.ConceptExt.Domain
	}
	return dto
}

// ArtifactSummaryDTO is the Wails/JSON wire type for a brief artifact listing
// entry returned by App.ListArtifacts. It provides enough context for the FE
// artifact-picker without exposing the full ArtifactMeta shape.
type ArtifactSummaryDTO struct {
	// ArtifactID is the artifact's stable identifier (e.g. a Go module path or
	// a paper DOI). Matches core.ArtifactRef.ArtifactID.
	ArtifactID string `json:"artifactID"`

	// Branch is the artifact's branch scope (e.g. "main"). Matches
	// core.ArtifactRef.Branch.
	Branch string `json:"branch"`

	// SourceURL is the canonical URL for the artifact's source.
	// Forwarded from ArtifactMeta.SourceURL; may be empty if not set.
	SourceURL string `json:"sourceURL"`

	// Description is a human-readable description of the artifact. Optional.
	Description string `json:"description"`
}

// artifactSummaryDTOFromRefAndMeta builds an ArtifactSummaryDTO from a
// core.ArtifactRef and the corresponding ports.ArtifactMeta. It is the
// ListArtifacts analogue of dtoFromMeta: it skips IngestTimestamp and
// ContentHash (not needed in the picker view) and inlines ref fields so the
// FE artifact-picker has both the identity key and the display metadata in one
// payload.
func artifactSummaryDTOFromRefAndMeta(artifactID, branch string, meta ports.ArtifactMeta) ArtifactSummaryDTO {
	return ArtifactSummaryDTO{
		ArtifactID:  artifactID,
		Branch:      branch,
		SourceURL:   meta.SourceURL,
		Description: meta.Description,
	}
}
