package mcp

import (
	"context"
	"fmt"

	sdkmcp "github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/core"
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
// how many nodes were enriched so the caller can confirm the token-free
// enrichment ran rather than silently doing nothing.
type ingestOutput struct {
	// EnrichedCount is the number of nodes that received an LLM summary.
	EnrichedCount int `json:"enriched_count"`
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

	// Build the sampling-backed enrichment port FIRST and fail loud before doing
	// any ingest work when the client cannot enrich — there is no point walking
	// and parsing a repository only to discover we cannot summarize it.
	port, err := buildSamplingPort(ctx, req)
	if err != nil {
		return nil, ingestOutput{}, fmt.Errorf("mcp: hylla_ingest: %w", err)
	}

	ref := in.ref()
	if err := s.newRunner().Ingest(ctx, in.Path, ref, ingestVersion); err != nil {
		return nil, ingestOutput{}, fmt.Errorf("mcp: hylla_ingest: structural ingest: %w", err)
	}

	count, err := s.enrichArtifact(ctx, ref, port)
	if err != nil {
		return nil, ingestOutput{}, fmt.Errorf("mcp: hylla_ingest: enrich: %w", err)
	}

	return nil, ingestOutput{EnrichedCount: count}, nil
}

// buildSamplingPort constructs the token-free MCP-sampling EnrichmentPort from
// the calling client's server session. It FAILS LOUD — never returning a usable
// port — when the session is absent or the client did not advertise the sampling
// capability, so the caller refuses the ingest loudly instead of producing a
// graph with empty summaries (§7.7).
//
// The provider/adapter wiring is: sampling.NewProvider(session) →
// LanguageModel(ctx, modelID) → fantasy.NewAdapter(model), yielding a
// ports.EnrichmentPort whose Enrich routes each summary call back through the
// client via sampling/createMessage.
func buildSamplingPort(ctx context.Context, req *sdkmcp.CallToolRequest) (ports.EnrichmentPort, error) {
	if req == nil || req.Session == nil {
		return nil, fmt.Errorf("no MCP session on request; cannot enrich without a sampling-capable client")
	}
	if !clientAdvertisedSampling(req.Session) {
		return nil, fmt.Errorf("client did not advertise the sampling capability; token-free enrichment requires it")
	}

	provider := sampling.NewProvider(req.Session, samplingProviderName, samplingModelHint)
	model, err := provider.LanguageModel(ctx, samplingModelHint)
	if err != nil {
		return nil, fmt.Errorf("build sampling language model: %w", err)
	}
	adapter, err := enrichfantasy.NewAdapter(model)
	if err != nil {
		return nil, fmt.Errorf("build enrichment adapter: %w", err)
	}
	return adapter, nil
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

// enrichArtifact queries every node in the artifact, enriches each one through
// the given EnrichmentPort, stamps the resulting summary, provenance, and an
// "enriched" status onto the node, and writes the enriched nodes back. It
// returns the count of nodes enriched.
//
// why Available first: the EnrichmentPort contract (§1.1.20) requires a
// single-shot capability probe before dispatching any unit — enrichment with no
// backend is a fail-loud condition (§7.7), never a silent no-op.
//
// why per-node: this enriches nodes INDEPENDENTLY rather than in bottom-up
// dependency order. The §6.3 bottom-up ordering (each node enriched with its
// already-enriched dep summaries) needs an edge read to compute the dep-set,
// which this slice does not wire. Per-node enrichment is the documented
// fast-follow's predecessor: every node still gets a summary, just without the
// dependency context. Bottom-up ordering lands once edge-read is available.
func (s *Server) enrichArtifact(ctx context.Context, ref core.ArtifactRef, port ports.EnrichmentPort) (int, error) {
	// Probe backend availability once before the loop. A non-nil error means
	// enrichment with no backend — fail loud per §7.7 rather than producing
	// an artifact full of empty summaries.
	if err := port.Available(ctx); err != nil {
		return 0, fmt.Errorf("enrichment backend unavailable: %w", err)
	}

	nodes, err := s.storage.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: ref})
	if err != nil {
		return 0, fmt.Errorf("query nodes: %w", err)
	}

	enriched := make([]ports.Node, 0, len(nodes))
	for _, n := range nodes {
		res, err := port.Enrich(ctx, ports.NodeContext{Node: n})
		if err != nil {
			return 0, fmt.Errorf("enrich node %q: %w", n.Core.ID, err)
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
