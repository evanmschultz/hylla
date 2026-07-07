package mcp

import (
	"context"
	"errors"
	"fmt"
	"sort"
	"strconv"
	"strings"

	sdkmcp "github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/concept"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// agentSummaryProvenance is the EnrichmentAlgoProvenance stamped on a node whose
// summary an MCP-client AGENT submitted via hylla_submit_summary (rather than the
// token-free MCP-sampling enrichment pass). It follows the §4.1.1
// "<algo-name>@<version>" convention so a later audit can distinguish
// agent-authored summaries from Hylla-driven ones. The "@v0" version marks this
// as the first agent-submission contract; a schema change bumps it.
const agentSummaryProvenance = "agent-submitted@v0"

// enrichmentContextInput is the typed input for hylla_enrichment_context. It
// embeds the mandatory (artifact_id, branch) scope gate plus the node whose
// enrichment context an agent wants to pull before summarizing it.
type enrichmentContextInput struct {
	scope
	// NodeID is the node to gather enrichment context for. Required.
	NodeID string `json:"node_id" jsonschema:"the node id to pull enrichment context for (required)"`
}

// enrichmentContextNode is the target-node projection returned by
// hylla_enrichment_context. Unlike the read-only nodeView it also carries the
// node's own text (Content) so a summarizing agent has the material to ground a
// summary without a second read.
type enrichmentContextNode struct {
	// ID is the node's stable identifier within the artifact.
	ID string `json:"id"`
	// Kind is the language-neutral node-kind discriminant.
	Kind string `json:"kind"`
	// FilePath is the file containing this node's source region, if any.
	FilePath string `json:"file_path,omitempty"`
	// Summary is the node's current enrichment summary, if any.
	Summary string `json:"summary,omitempty"`
	// Content is the node's own stored text (NodeCore.Content) where Hylla holds
	// it. When Hylla stores no body text for the node (e.g. a code node that
	// carries only a byte-region locator) this falls back to FilePath so the
	// agent reads the file itself — Content is NEVER fabricated.
	Content string `json:"content,omitempty"`
}

// enrichmentContextChild is one CONTAINMENT child projection returned by
// hylla_enrichment_context. A summarizing agent grounds the parent summary in
// these children per the §6.3 bottom-up grounding gate.
type enrichmentContextChild struct {
	// ID is the child node's stable identifier.
	ID string `json:"id"`
	// Kind is the child's node-kind discriminant.
	Kind string `json:"kind"`
	// Summary is the child's current summary, if any. Empty means the child was
	// not summarized yet — the parent is not ready per the completeness gate.
	Summary string `json:"summary,omitempty"`
}

// enrichmentContextOutput is the structured output for hylla_enrichment_context.
// It bundles the target node, its containment children, and the completeness
// verdict so an agent knows whether it may summarize the node now.
type enrichmentContextOutput struct {
	// Node is the target node projection with its own text.
	Node enrichmentContextNode `json:"node"`
	// Children are the target's CONTAINMENT children (id, kind, summary).
	Children []enrichmentContextChild `json:"children"`
	// Ready reports whether every containment child already has a non-empty
	// summary (or is enrichment-ineligible) — the §6.3 bottom-up gate. When
	// false the agent must summarize the Unsummarized children first.
	Ready bool `json:"ready"`
	// Unsummarized is the sorted list of containment-child ids still missing a
	// summary, empty when Ready is true. Deterministically ordered so callers
	// see a stable offender list across calls.
	Unsummarized []string `json:"unsummarized"`
}

// handleEnrichmentContext serves hylla_enrichment_context. It pulls the target
// node (fail-loud on an unknown node), derives its CONTAINMENT children from the
// node's outgoing edges (the same buildContainmentChildren semantics the
// enrichment scheduler uses), and reports the child-completeness readiness so an
// MCP-client agent can drive bottom-up summarization WITHOUT any sampling
// capability of its own. It is READ-ONLY.
func (s *Server) handleEnrichmentContext(
	ctx context.Context,
	_ *sdkmcp.CallToolRequest,
	in enrichmentContextInput,
) (*sdkmcp.CallToolResult, enrichmentContextOutput, error) {
	if err := in.validate(); err != nil {
		return nil, enrichmentContextOutput{}, err
	}
	if in.NodeID == "" {
		return nil, enrichmentContextOutput{}, fmt.Errorf("mcp: hylla_enrichment_context: node_id is required")
	}
	ref := in.ref()

	node, err := s.storage.ReadNode(ctx, ref, in.NodeID)
	if err != nil {
		if errors.Is(err, ports.ErrArtifactNotFound) {
			return nil, enrichmentContextOutput{}, fmt.Errorf(
				"mcp: hylla_enrichment_context: node %q not found in scope: %w", in.NodeID, err)
		}
		return nil, enrichmentContextOutput{}, fmt.Errorf("mcp: hylla_enrichment_context: %w", err)
	}

	childIDs, byID, err := s.containmentContext(ctx, ref, in.NodeID)
	if err != nil {
		return nil, enrichmentContextOutput{}, fmt.Errorf("mcp: hylla_enrichment_context: %w", err)
	}
	unsummarized := containmentReadiness(childIDs, byID)

	children := make([]enrichmentContextChild, 0, len(childIDs))
	for _, id := range childIDs {
		c := byID[id]
		children = append(children, enrichmentContextChild{
			ID:      id,
			Kind:    c.Core.Kind,
			Summary: c.Core.Summary,
		})
	}

	// Content = the node's own stored text; fall back to FilePath (never a
	// fabricated body) so an agent reading a locator-only code node knows which
	// file to open.
	content := node.Core.Content
	if content == "" {
		content = node.Core.FilePath
	}

	return nil, enrichmentContextOutput{
		Node: enrichmentContextNode{
			ID:       node.Core.ID,
			Kind:     node.Core.Kind,
			FilePath: node.Core.FilePath,
			Summary:  node.Core.Summary,
			Content:  content,
		},
		Children:     children,
		Ready:        len(unsummarized) == 0,
		Unsummarized: unsummarized,
	}, nil
}

// containmentContext returns the CONTAINMENT child ids of nodeID within ref plus
// an id→Node map of every node in the artifact, in two scoped storage reads. The
// child ids are derived from nodeID's OUTGOING edges via buildContainmentChildren
// (source=parent → target=child, containment relation kinds only), mirroring the
// enrichment scheduler's adjacency exactly. The by-id map is built from a full
// QueryNodes so the caller can look up each child's summary/status to evaluate
// the completeness gate — the same read shape enrichArtifact uses.
func (s *Server) containmentContext(
	ctx context.Context,
	ref core.ArtifactRef,
	nodeID string,
) ([]string, map[string]ports.Node, error) {
	edges, err := s.queryAllEdges(ctx, ports.EdgeQuery{ArtifactRef: ref, SourceNodeID: nodeID})
	if err != nil {
		return nil, nil, fmt.Errorf("query edges: %w", err)
	}
	childIDs := buildContainmentChildren(edges)[nodeID]

	nodes, err := s.queryAllNodes(ctx, ports.NodeQuery{ArtifactRef: ref})
	if err != nil {
		return nil, nil, fmt.Errorf("query nodes: %w", err)
	}
	byID := make(map[string]ports.Node, len(nodes))
	for _, n := range nodes {
		byID[n.Core.ID] = n
	}
	return childIDs, byID, nil
}

// agentQueryPageSize is the page size the agent-tool storage reads use when
// draining QueryNodes / QueryEdges via cursor pagination. The StoragePort caps
// an unbounded (Limit <= 0) query at an adapter-defined default (the DGraph
// adapter's defaultQueryLimit = 100), silently truncating any artifact with
// more rows than that — which made the §6.3 containment-completeness gate see
// only the first 100 children of a 111-node artifact (100 real + 10 phantom
// "unsummarized"). Draining page-by-page with an explicit Limit + Cursor reads
// EVERY row. 100 matches the adapter default; it is a page size, NOT a cap —
// the loop keeps requesting successive pages until the store is drained.
const agentQueryPageSize = 100

// queryAllNodes drains QueryNodes exhaustively via the port's Cursor pagination,
// returning every node in scope regardless of the adapter's default query cap.
// It requests fixed-size pages (agentQueryPageSize) at an increasing opaque
// offset cursor and stops when a page comes back short (fewer rows than the page
// size), which — per the offset-pagination contract — marks the final page. No
// arbitrary big-number Limit is used, so the drain is correct for artifacts of
// any size.
func (s *Server) queryAllNodes(ctx context.Context, q ports.NodeQuery) ([]ports.Node, error) {
	var all []ports.Node
	for offset := 0; ; {
		q.Limit = agentQueryPageSize
		q.Cursor = strconv.Itoa(offset)
		page, err := s.storage.QueryNodes(ctx, q)
		if err != nil {
			return nil, err
		}
		all = append(all, page...)
		if len(page) < agentQueryPageSize {
			return all, nil
		}
		offset += len(page)
	}
}

// queryAllEdges drains QueryEdges exhaustively via the port's Cursor pagination,
// the edge-read twin of queryAllNodes. It exists for the same reason: an
// artifact whose parent has more containment edges than the adapter's default
// cap would otherwise report only the first page of children, breaking the
// completeness gate. Fixed-size pages at an increasing offset cursor, stopping
// on the first short page.
func (s *Server) queryAllEdges(ctx context.Context, q ports.EdgeQuery) ([]ports.Edge, error) {
	var all []ports.Edge
	for offset := 0; ; {
		q.Limit = agentQueryPageSize
		q.Cursor = strconv.Itoa(offset)
		page, err := s.storage.QueryEdges(ctx, q)
		if err != nil {
			return nil, err
		}
		all = append(all, page...)
		if len(page) < agentQueryPageSize {
			return all, nil
		}
		offset += len(page)
	}
}

// containmentReadiness reports the sorted list of childIDs that are NOT yet
// satisfied for the §6.3 bottom-up grounding gate, reimplementing the
// internal/enrich/enforce.go containmentComplete check from storage reads (no
// unexported enrich internals imported). A child is SATISFIED when it is
// enrichment-ineligible (produces no summary by design) or carries a non-empty
// summary; a child absent from byID or carrying an empty summary is
// UNSUMMARIZED. The result is sorted so the first offender is deterministic
// across map-iteration orders, matching enforce.go's stable first-offender scan.
func containmentReadiness(childIDs []string, byID map[string]ports.Node) []string {
	if len(childIDs) == 0 {
		return nil
	}
	sorted := make([]string, len(childIDs))
	copy(sorted, childIDs)
	sort.Strings(sorted)

	var unsummarized []string
	for _, id := range sorted {
		n, ok := byID[id]
		if ok && n.Core.EnrichmentStatus == ports.EnrichmentStatusIneligible {
			continue // ineligible by design — satisfied without a summary.
		}
		if ok && n.Core.Summary != "" {
			continue // enriched first with real content — satisfied.
		}
		unsummarized = append(unsummarized, id)
	}
	return unsummarized
}

// submitSummaryInput is the typed input for hylla_submit_summary. It embeds the
// mandatory scope gate plus the node id and the agent-authored summary to persist.
type submitSummaryInput struct {
	scope
	// NodeID is the node to attach the summary to. Required.
	NodeID string `json:"node_id" jsonschema:"the node id to summarize (required)"`
	// Summary is the agent-authored grounded summary to persist. Required; an
	// empty summary is refused.
	Summary string `json:"summary" jsonschema:"the grounded summary text to persist (required, non-empty)"`
}

// submitSummaryOutput is the structured output for hylla_submit_summary.
type submitSummaryOutput struct {
	// NodeID echoes the node the summary was persisted onto.
	NodeID string `json:"node_id"`
	// OK is true when the summary was persisted.
	OK bool `json:"ok"`
}

// handleSubmitSummary serves hylla_submit_summary. It enforces the §6.3 bottom-up
// grounding gate — refusing to persist a parent summary until every CONTAINMENT
// child is summarized (naming the first offender deterministically) — then stamps
// the agent-authored summary + provenance + enriched status onto the node exactly
// as the enrichment pass does and writes it back via the same WriteNodes upsert.
// This lets a sampling-less MCP-client agent drive enrichment bottom-up.
func (s *Server) handleSubmitSummary(
	ctx context.Context,
	_ *sdkmcp.CallToolRequest,
	in submitSummaryInput,
) (*sdkmcp.CallToolResult, submitSummaryOutput, error) {
	if err := in.validate(); err != nil {
		return nil, submitSummaryOutput{}, err
	}
	if in.NodeID == "" {
		return nil, submitSummaryOutput{}, fmt.Errorf("mcp: hylla_submit_summary: node_id is required")
	}
	if strings.TrimSpace(in.Summary) == "" {
		return nil, submitSummaryOutput{}, fmt.Errorf("mcp: hylla_submit_summary: summary is required (empty summary refused)")
	}
	ref := in.ref()

	// Fail loud on an unknown node before evaluating the gate.
	node, err := s.storage.ReadNode(ctx, ref, in.NodeID)
	if err != nil {
		if errors.Is(err, ports.ErrArtifactNotFound) {
			return nil, submitSummaryOutput{}, fmt.Errorf(
				"mcp: hylla_submit_summary: node %q not found in scope: %w", in.NodeID, err)
		}
		return nil, submitSummaryOutput{}, fmt.Errorf("mcp: hylla_submit_summary: %w", err)
	}

	childIDs, byID, err := s.containmentContext(ctx, ref, in.NodeID)
	if err != nil {
		return nil, submitSummaryOutput{}, fmt.Errorf("mcp: hylla_submit_summary: %w", err)
	}
	if unsummarized := containmentReadiness(childIDs, byID); len(unsummarized) > 0 {
		return nil, submitSummaryOutput{}, fmt.Errorf(
			"mcp: hylla_submit_summary: node %q cannot be summarized: containment child %q was not "+
				"summarized first (a parent summary must be grounded in ALL of its containment children)",
			in.NodeID, unsummarized[0])
	}

	node.Core.Summary = in.Summary
	node.Core.EnrichmentAlgoProvenance = agentSummaryProvenance
	node.Core.EnrichmentStatus = ports.EnrichmentStatusEnriched
	if err := s.storage.WriteNodes(ctx, []ports.Node{node}); err != nil {
		return nil, submitSummaryOutput{}, fmt.Errorf("mcp: hylla_submit_summary: write node: %w", err)
	}
	return nil, submitSummaryOutput{NodeID: in.NodeID, OK: true}, nil
}

// submitConceptSubmission is one concept an agent identified across the
// artifact's nodes: a human-readable label plus the ids of the nodes that
// express it (and an optional domain path copied onto the concept node).
type submitConceptSubmission struct {
	// Label is the human-readable concept name; slugified per §6.9. Required.
	Label string `json:"label" jsonschema:"human-readable concept label (required)"`
	// NodeIDs are the ids of the artifact nodes that express this concept. Each
	// yields one concept→source "expresses" edge. Every id must exist in the
	// artifact.
	NodeIDs []string `json:"node_ids" jsonschema:"ids of the nodes that express this concept"`
	// Domain is the optional domain-hierarchy path copied onto the concept node.
	Domain string `json:"domain,omitempty" jsonschema:"optional domain-hierarchy path for the concept"`
}

// submitConceptsInput is the typed input for hylla_submit_concepts. It embeds the
// mandatory scope gate plus the concepts the agent identified.
type submitConceptsInput struct {
	scope
	// Concepts are the agent-identified cross-file concepts to mint. Required.
	Concepts []submitConceptSubmission `json:"concepts" jsonschema:"the agent-identified concepts to mint (required)"`
}

// submitConceptsOutput is the structured output for hylla_submit_concepts.
type submitConceptsOutput struct {
	// ConceptCount is the number of concept.* nodes minted (corpus-scoped).
	ConceptCount int `json:"concept_count"`
	// EdgeCount is the number of concept→source "expresses" edges written.
	EdgeCount int `json:"edge_count"`
}

// presetExtractor is a concept.ConceptExtractor that maps AGENT-submitted concept
// labels + node ids onto ports so the concept engine mints the SAME node/edge
// shapes the sampling-backed extractor produces — WITHOUT any LLM call. It is the
// seam that lets a sampling-less MCP-client agent drive concept minting: the agent
// did the "grouping" reasoning itself and submits the result. It fails loud on an
// empty label or a node id absent from the artifact's node set (the nodes the
// engine passes it), so a bad submission never mints a dangling concept.
type presetExtractor struct {
	concepts []submitConceptSubmission
}

// ExtractConcepts validates each submitted concept against the artifact's node
// set (the nodes the engine hands it) and maps it onto a concept.ExtractedConcept.
// It fails loud — never a partial set — on an empty label or a node id not in the
// artifact, mirroring the fail-loud discipline of the engine it feeds (§1.1.20).
func (p *presetExtractor) ExtractConcepts(_ context.Context, nodes []ports.Node) ([]concept.ExtractedConcept, error) {
	valid := make(map[string]struct{}, len(nodes))
	for _, n := range nodes {
		valid[n.Core.ID] = struct{}{}
	}
	out := make([]concept.ExtractedConcept, 0, len(p.concepts))
	for i, c := range p.concepts {
		if strings.TrimSpace(c.Label) == "" {
			return nil, fmt.Errorf("mcp: submit_concepts: concept %d has an empty label", i)
		}
		for _, id := range c.NodeIDs {
			if _, ok := valid[id]; !ok {
				return nil, fmt.Errorf(
					"mcp: submit_concepts: concept %q references node %q which is not in the artifact", c.Label, id)
			}
		}
		out = append(out, concept.ExtractedConcept{
			Label:         c.Label,
			Domain:        c.Domain,
			SourceNodeIDs: c.NodeIDs,
		})
	}
	return out, nil
}

// handleSubmitConcepts serves hylla_submit_concepts. It runs the EXACT concept
// engine pass hylla_ingest's extractConcepts uses — a preset-backed extractor
// feeding concept.NewEngine over a MemSlugRegistry, minting corpus-scope concept
// nodes and per-artifact "expresses" edges with the same dedup — but sources the
// concepts from the agent's submission instead of a sampling call. This closes
// the SPEC §1.1.21 gap for agents with no sampling capability.
func (s *Server) handleSubmitConcepts(
	ctx context.Context,
	_ *sdkmcp.CallToolRequest,
	in submitConceptsInput,
) (*sdkmcp.CallToolResult, submitConceptsOutput, error) {
	if err := in.validate(); err != nil {
		return nil, submitConceptsOutput{}, err
	}
	if len(in.Concepts) == 0 {
		return nil, submitConceptsOutput{}, fmt.Errorf("mcp: hylla_submit_concepts: concepts is required (empty submission refused)")
	}
	ref := in.ref()

	nodes, err := s.queryAllNodes(ctx, ports.NodeQuery{ArtifactRef: ref})
	if err != nil {
		return nil, submitConceptsOutput{}, fmt.Errorf("mcp: hylla_submit_concepts: query nodes: %w", err)
	}
	// Exclude prior concept.* nodes so the artifact node set an agent may
	// reference is the code/doc surface, never the engine's own output — the
	// same eligibility filter extractConcepts applies.
	eligible := make([]ports.Node, 0, len(nodes))
	for _, n := range nodes {
		if strings.HasPrefix(n.Core.Kind, "concept.") {
			continue
		}
		eligible = append(eligible, n)
	}

	engine, err := concept.NewEngine(&presetExtractor{concepts: in.Concepts}, concept.NewMemSlugRegistry())
	if err != nil {
		return nil, submitConceptsOutput{}, fmt.Errorf("mcp: hylla_submit_concepts: build engine: %w", err)
	}
	result, err := engine.Extract(ctx, ref, eligible)
	if err != nil {
		return nil, submitConceptsOutput{}, fmt.Errorf("mcp: hylla_submit_concepts: extract: %w", err)
	}

	if len(result.Nodes) > 0 {
		// Establish the reserved corpus artifact row before writing concept nodes
		// into it so __corpus__ is a real, queryable scope (mirrors extractConcepts).
		if err := s.storage.UpsertArtifact(ctx, concept.CorpusRef, ports.ArtifactMeta{
			Description: "reserved global corpus scope for cross-artifact concept identity",
		}); err != nil {
			return nil, submitConceptsOutput{}, fmt.Errorf("mcp: hylla_submit_concepts: upsert corpus artifact: %w", err)
		}
		if err := s.storage.WriteNodes(ctx, result.Nodes); err != nil {
			return nil, submitConceptsOutput{}, fmt.Errorf("mcp: hylla_submit_concepts: write %d concept nodes: %w", len(result.Nodes), err)
		}
	}
	if len(result.Edges) > 0 {
		if err := s.storage.WriteEdges(ctx, result.Edges); err != nil {
			return nil, submitConceptsOutput{}, fmt.Errorf("mcp: hylla_submit_concepts: write %d concept edges: %w", len(result.Edges), err)
		}
	}
	return nil, submitConceptsOutput{ConceptCount: len(result.Nodes), EdgeCount: len(result.Edges)}, nil
}
