package mcp

import (
	"context"
	"fmt"
	"strings"
	"sync"

	fantasyai "charm.land/fantasy"
	sdkmcp "github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/concept"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/enrich"
	enrichfantasy "github.com/evanmschultz/hylla/internal/enrich/fantasy"
	"github.com/evanmschultz/hylla/internal/enrich/sampling"
	"github.com/evanmschultz/hylla/internal/ports"
)

// ingestVersion is the version_start stamped on every node/edge written by the
// hylla_ingest tool. The tool's argument surface is deliberately minimal
// (path, artifact_id, branch) per the token-free enrichment slice, so a fixed
// version is used: forward-only re-ingest semantics (§3.1.13) are owned by the
// storage adapter, and exposing version on the MCP wire is a separate slice.
const ingestVersion int64 = 1

// samplingProviderName labels the MCP-sampling enrichment provider in node
// provenance. The connecting client supplies the actual model, so the model id
// below is only a best-effort hint reported before the client responds.
const (
	samplingProviderName = "mcp-sampling"
	samplingModelHint    = "mcp-sampling-client-default"
)

// ingestInput is the typed input for the hylla_ingest tool. It embeds the
// mandatory (artifact_id, branch) scope gate and adds the filesystem path of
// the repository to ingest.
type ingestInput struct {
	scope
	// Path is the filesystem path of the repository to ingest. Required.
	Path string `json:"path" jsonschema:"the filesystem path of the repository to ingest (required)"`
}

// ingestOutput is the structured output for the hylla_ingest tool. It reports
// how many nodes were enriched and how many cross-file concept nodes were
// minted so the caller can confirm the token-free enrichment + concept-grouping
// passes ran rather than silently doing nothing.
type ingestOutput struct {
	// EnrichedCount is the number of nodes that received an LLM summary.
	EnrichedCount int `json:"enriched_count"`

	// ConceptCount is the number of concept.* nodes minted by the cross-file
	// concept-group extraction pass that runs after enrichment.
	ConceptCount int `json:"concept_count"`
}

// samplingPorts bundles the two sampling-backed seams handleIngest needs from a
// SINGLE client session: the EnrichmentPort that summarizes each node bottom-up,
// and the underlying fantasy.LanguageModel reused for cross-file concept
// extraction. Returning both from one buildSamplingPort call guarantees concept
// extraction reuses the SAME sampling channel the enrichment pass used rather
// than opening a second one.
type samplingPorts struct {
	// enrich is the bottom-up summarization port (one summary per node).
	enrich ports.EnrichmentPort
	// model is the raw sampling language model, reused by the concept extractor
	// for the cross-summary grouping call.
	model fantasyai.LanguageModel
}

// handleIngest serves hylla_ingest. It (1) runs the structural ingest Runner
// over the requested path, (2) builds a token-free MCP-sampling EnrichmentPort
// from the calling client's session, and (3) enriches every node in the
// artifact with an LLM summary routed back through the client's sampling
// capability — no Hylla-held API key is involved.
//
// It FAILS LOUD when the client did not advertise sampling (or the session is
// nil): rather than silently returning a structural-only graph, the call errors
// so the operator learns the client cannot enrich. Enrichment with no backend is
// never a silent no-op (§7.7).
func (s *Server) handleIngest(
	ctx context.Context,
	req *sdkmcp.CallToolRequest,
	in ingestInput,
) (*sdkmcp.CallToolResult, ingestOutput, error) {
	if err := in.validate(); err != nil {
		return nil, ingestOutput{}, err
	}
	if in.Path == "" {
		return nil, ingestOutput{}, fmt.Errorf("mcp: hylla_ingest: path is required")
	}

	// Build the sampling-backed seams FIRST and fail loud before doing any ingest
	// work when the client cannot enrich — there is no point walking and parsing
	// a repository only to discover we cannot summarize it. The SAME session
	// yields both the enrichment port and the concept-extraction model.
	sp, err := buildSamplingPort(ctx, req)
	if err != nil {
		return nil, ingestOutput{}, fmt.Errorf("mcp: hylla_ingest: %w", err)
	}

	ref := in.ref()
	if err := s.newRunner().Ingest(ctx, in.Path, ref, ingestVersion); err != nil {
		return nil, ingestOutput{}, fmt.Errorf("mcp: hylla_ingest: structural ingest: %w", err)
	}

	count, err := s.enrichArtifact(ctx, ref, sp.enrich)
	if err != nil {
		return nil, ingestOutput{}, fmt.Errorf("mcp: hylla_ingest: enrich: %w", err)
	}

	// Concept extraction runs AFTER enrichment so it reasons over the freshly
	// stamped node summaries. It reuses the same sampling channel via sp.model.
	conceptCount, err := s.extractConcepts(ctx, ref, sp.model)
	if err != nil {
		return nil, ingestOutput{}, fmt.Errorf("mcp: hylla_ingest: concepts: %w", err)
	}

	return nil, ingestOutput{EnrichedCount: count, ConceptCount: conceptCount}, nil
}

// buildSamplingPort constructs the token-free MCP-sampling seams from the
// calling client's server session: BOTH the EnrichmentPort that summarizes each
// node AND the underlying fantasy.LanguageModel reused for concept extraction.
// It FAILS LOUD — never returning a usable seam bundle — when the session is
// absent or the client did not advertise the sampling capability, so the caller
// refuses the ingest loudly instead of producing a graph with empty summaries
// (§7.7).
//
// One provider/session yields both seams so concept extraction does NOT open a
// second sampling channel: sampling.NewProvider(session) → LanguageModel(ctx,
// modelID) → {fantasy.NewAdapter(model) for enrichment, model itself for
// concept grouping}.
func buildSamplingPort(ctx context.Context, req *sdkmcp.CallToolRequest) (samplingPorts, error) {
	if req == nil || req.Session == nil {
		return samplingPorts{}, fmt.Errorf("no MCP session on request; cannot enrich without a sampling-capable client")
	}
	if !clientAdvertisedSampling(req.Session) {
		return samplingPorts{}, fmt.Errorf("client did not advertise the sampling capability; token-free enrichment requires it")
	}

	provider := sampling.NewProvider(req.Session, samplingProviderName, samplingModelHint)
	model, err := provider.LanguageModel(ctx, samplingModelHint)
	if err != nil {
		return samplingPorts{}, fmt.Errorf("build sampling language model: %w", err)
	}
	adapter, err := enrichfantasy.NewAdapter(model)
	if err != nil {
		return samplingPorts{}, fmt.Errorf("build enrichment adapter: %w", err)
	}
	return samplingPorts{enrich: adapter, model: model}, nil
}

// clientAdvertisedSampling reports whether the connecting client declared the
// sampling capability during initialization. It reads the capability off the
// session's InitializeParams; a missing params/capabilities block is treated as
// "no sampling" so the caller fails loud rather than calling CreateMessage on a
// client that never opted in.
func clientAdvertisedSampling(session *sdkmcp.ServerSession) bool {
	params := session.InitializeParams()
	if params == nil || params.Capabilities == nil {
		return false
	}
	return params.Capabilities.Sampling != nil
}

// enrichArtifact reads the artifact's structural graph (nodes + edges), derives
// the bottom-up dependency adjacency from the containment/dependency edges, and
// runs the internal/enrich ready-queue Scheduler so enrichment is BOTTOM-UP
// (deps enriched first), concurrent (NOT level-serial), and SCC-collapsed —
// exactly the §6.3/§7.1 ordering the scheduler already implements. It then
// stamps every produced summary + provenance + "enriched" status onto the node
// and writes the enriched nodes back, returning the count enriched.
//
// why Available first is delegated: the Scheduler probes port.Available once
// up-front (§1.1.20) and fails the whole run loudly if the backend is down — so
// enrichment with no backend stays a fail-loud condition (§7.7), never a silent
// no-op, without a duplicate probe here.
//
// why the dep direction: a containment edge is SourceNodeID=parent →
// TargetNodeID=child (see internal/ingest builder relationContains). Bottom-up
// (§6.3) means a CHILD is enriched before its PARENT so the parent's summary can
// build on its children's summaries. So the PARENT (edge source) DEPENDS ON the
// CHILD (edge target): depAdjacency[source] gains target. Leaves enrich first,
// containers last.
func (s *Server) enrichArtifact(ctx context.Context, ref core.ArtifactRef, port ports.EnrichmentPort) (int, error) {
	nodes, err := s.storage.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: ref})
	if err != nil {
		return 0, fmt.Errorf("query nodes: %w", err)
	}
	edges, err := s.storage.QueryEdges(ctx, ports.EdgeQuery{ArtifactRef: ref})
	if err != nil {
		return 0, fmt.Errorf("query edges: %w", err)
	}

	depAdjacency := buildDepAdjacency(edges)
	containmentChildren := buildContainmentChildren(edges)

	// Wrap the port so each Enrich result is captured by node id: the Scheduler
	// drives enrichment but does not hand per-node results back, so the recorder
	// is how we recover the summaries/provenance to persist after the cascade.
	rec := &recordingPort{inner: port, results: make(map[string]ports.EnrichResult)}

	if err := enrich.Schedule(ctx, nodes, depAdjacency, containmentChildren, rec); err != nil {
		return 0, fmt.Errorf("schedule enrichment: %w", err)
	}

	enriched := make([]ports.Node, 0, len(nodes))
	for _, n := range nodes {
		res, ok := rec.result(n.Core.ID)
		if !ok {
			// The node was pre-satisfied (already enriched/ineligible) so the
			// Scheduler never dispatched it. Leave it untouched — re-stamping
			// would clobber an existing summary with an empty one.
			continue
		}
		n.Core.Summary = res.Summary
		// Stamp provenance so §4.1.1 auditability data survives WriteNodes.
		// Dropping res.Provenance here would silently discard the algorithm
		// identifier and model-id that callers rely on to trace results back to
		// the enrichment backend.
		n.Core.EnrichmentAlgoProvenance = res.Provenance
		n.Core.EnrichmentStatus = ports.EnrichmentStatusEnriched
		enriched = append(enriched, n)
	}

	if len(enriched) > 0 {
		if err := s.storage.WriteNodes(ctx, enriched); err != nil {
			return 0, fmt.Errorf("write %d enriched nodes: %w", len(enriched), err)
		}
	}
	return len(enriched), nil
}

// extractConcepts runs the cross-file CONCEPT-GROUP extraction pass after
// enrichment. It reads the artifact's nodes, EXCLUDES any already-minted
// concept.* nodes (so a re-ingest does not feed prior concepts back into the
// grouping LLM and recursively concept-ify concepts), runs the internal/concept
// Engine over the remaining enriched code/doc nodes, and persists the minted
// concept nodes + their "expresses" edges. It returns the number of concept
// nodes minted.
//
// Scope split (Q2, §4.10): the Engine mints concept NODES in the reserved
// concept.CorpusRef scope (so the same slug collapses across artifacts via the
// storage adapter's idempotent upsert) and "expresses" EDGES in this artifact's
// scope. This pass persists each slice to whatever scope the Engine stamped on
// it — WriteNodes lands the corpus rows, WriteEdges the per-artifact rows.
//
// The concept.* exclusion is now DEFENSE-IN-DEPTH rather than load-bearing:
// because concept nodes live in CorpusRef (not this per-artifact ref), the
// QueryNodes below — scoped to ref — does not even return them. The prefix skip
// remains as a cheap guard against any future scope change feeding concepts back
// into the grouping LLM. It is client-side because ports.NodeQuery.Kind is a
// single-value filter: there is no "kind NOT LIKE concept.%" query.
//
// Fail-loud: a QueryNodes/WriteNodes/WriteEdges error or an Engine error aborts
// loudly (§1.1.20) rather than silently emitting a partial concept set. When
// there are no eligible nodes the pass is a no-op returning 0 — nothing to
// group is a legitimate empty result, not a failure.
func (s *Server) extractConcepts(ctx context.Context, ref core.ArtifactRef, model fantasyai.LanguageModel) (int, error) {
	nodes, err := s.storage.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: ref})
	if err != nil {
		return 0, fmt.Errorf("query nodes: %w", err)
	}

	eligible := make([]ports.Node, 0, len(nodes))
	for _, n := range nodes {
		// Skip concept.* nodes minted by a prior run so the grouping pass reasons
		// only over code/doc summaries, never over its own output.
		if strings.HasPrefix(n.Core.Kind, "concept.") {
			continue
		}
		eligible = append(eligible, n)
	}
	if len(eligible) == 0 {
		return 0, nil
	}

	extractor, err := newSamplingConceptExtractor(model)
	if err != nil {
		return 0, fmt.Errorf("build concept extractor: %w", err)
	}
	engine, err := concept.NewEngine(extractor, newMemSlugRegistry())
	if err != nil {
		return 0, fmt.Errorf("build concept engine: %w", err)
	}

	result, err := engine.Extract(ctx, ref, eligible)
	if err != nil {
		return 0, fmt.Errorf("extract concepts: %w", err)
	}

	if len(result.Nodes) > 0 {
		// Establish the reserved corpus artifact row BEFORE writing concept
		// nodes into it. Concept NODES live in concept.CorpusRef (the
		// __corpus__ scope) so the same slug collapses across artifacts; that
		// scope must be a REAL Artifact row, not a dangling reference, so a
		// ReadArtifact(CorpusRef) resolves and the corpus is a first-class
		// queryable scope. UpsertArtifact is idempotent on (artifact_id,
		// branch), so re-ingesting any artifact simply re-asserts the single
		// shared corpus row rather than duplicating it (§4.10, Q2).
		if err := s.storage.UpsertArtifact(ctx, concept.CorpusRef, ports.ArtifactMeta{
			Description: "reserved global corpus scope for cross-artifact concept identity",
		}); err != nil {
			return 0, fmt.Errorf("upsert corpus artifact: %w", err)
		}
		if err := s.storage.WriteNodes(ctx, result.Nodes); err != nil {
			return 0, fmt.Errorf("write %d concept nodes: %w", len(result.Nodes), err)
		}
	}
	if len(result.Edges) > 0 {
		if err := s.storage.WriteEdges(ctx, result.Edges); err != nil {
			return 0, fmt.Errorf("write %d concept edges: %w", len(result.Edges), err)
		}
	}
	return len(result.Nodes), nil
}

// buildDepAdjacency derives the bottom-up dependency adjacency the Scheduler
// consumes from the artifact's structural edges. Per the §6.3 ordering, the
// edge SOURCE (the container/dependent) depends on the edge TARGET (the
// contained/dependency), so the target must enrich first. The result maps each
// source node id to the list of target node ids it depends on. Edges with an
// empty source or target are skipped — a malformed edge must not silently inject
// a phantom "" dependency that would never resolve.
func buildDepAdjacency(edges []ports.Edge) map[string][]string {
	adj := make(map[string][]string, len(edges))
	for _, e := range edges {
		if e.SourceNodeID == "" || e.TargetNodeID == "" {
			continue
		}
		adj[e.SourceNodeID] = append(adj[e.SourceNodeID], e.TargetNodeID)
	}
	return adj
}

// containmentRelationKinds is the set of structural CONTAINMENT RelationKinds —
// the hierarchy along which a parent's summary must be grounded in its children
// (the §6.3 grounding gate). These mirror the producers: internal/ingest emits
// "code.contains" (a file/type contains its declarations) and internal/ingest's
// doc path emits "doc.contains" (a heading contains its nested sections). Other
// relation kinds (calls/implements/cites) influence ORDER but are NOT the
// containment hierarchy and so are excluded from the completeness gate.
var containmentRelationKinds = map[string]struct{}{
	"code.contains": {},
	"doc.contains":  {},
}

// buildContainmentChildren derives the CONTAINMENT-ONLY hierarchy view the
// Scheduler's §6.3 grounding gate consumes. Unlike buildDepAdjacency (which maps
// every dep edge), this maps a PARENT node id to the ids of its containment
// CHILDREN — and only for edges whose RelationKind is a structural containment
// kind. The edge direction matches buildDepAdjacency: SourceNodeID is the
// container (parent), TargetNodeID is the contained (child), so the map keys on
// the source and lists the targets. Edges with an empty source or target, or a
// non-containment RelationKind, are skipped — only the true hierarchy gates
// parent enrichment.
func buildContainmentChildren(edges []ports.Edge) map[string][]string {
	children := make(map[string][]string)
	for _, e := range edges {
		if e.SourceNodeID == "" || e.TargetNodeID == "" {
			continue
		}
		if _, ok := containmentRelationKinds[e.RelationKind]; !ok {
			continue
		}
		children[e.SourceNodeID] = append(children[e.SourceNodeID], e.TargetNodeID)
	}
	return children
}

// recordingPort decorates an EnrichmentPort, capturing each Enrich result keyed
// by the dispatched node id (and every SCC member id for a collapsed cycle), so
// the caller can persist the produced summaries after the Scheduler — which does
// not return per-node results — completes. It is concurrency-safe because the
// Scheduler dispatches Enrich from a bounded worker pool (§7.1).
type recordingPort struct {
	inner ports.EnrichmentPort

	mu      sync.Mutex
	results map[string]ports.EnrichResult
}

// Available delegates to the wrapped port's capability probe (§1.1.20).
func (r *recordingPort) Available(ctx context.Context) error { return r.inner.Available(ctx) }

// Enrich delegates to the wrapped port and, on success, records the result for
// the representative node and every SCC member (so a collapsed cycle's members
// all receive the shared summary). The mutex is held only for the short map
// write, never across the inner Enrich call (§1.1.17(f)).
func (r *recordingPort) Enrich(ctx context.Context, nc ports.NodeContext) (ports.EnrichResult, error) {
	res, err := r.inner.Enrich(ctx, nc)
	if err != nil {
		return ports.EnrichResult{}, err
	}
	r.mu.Lock()
	r.results[nc.Node.Core.ID] = res
	for _, m := range nc.SCCMembers {
		r.results[m.Core.ID] = res
	}
	r.mu.Unlock()
	return res, nil
}

// result returns the captured EnrichResult for a node id, and whether one was
// recorded (false for a pre-satisfied node the Scheduler never dispatched).
func (r *recordingPort) result(id string) (ports.EnrichResult, bool) {
	r.mu.Lock()
	defer r.mu.Unlock()
	res, ok := r.results[id]
	return res, ok
}
