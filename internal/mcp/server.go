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
	"github.com/evanmschultz/hylla/internal/debrief"
	"github.com/evanmschultz/hylla/internal/ingest"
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

	// parser is the structural parser boundary used by the hylla_ingest WRITE
	// tool to build the ingest Runner. It is OPTIONAL: a Server constructed
	// without WithParser exposes only the READ tools, so the read-only surface
	// (the original three tools) keeps its exact prior construction with no
	// parser dependency. hylla_ingest is registered only when a parser is wired,
	// because there is no meaningful ingest without one.
	parser ports.ParserPort

	// recipes is the registered §6.13 debrief recipe set. It is OPTIONAL: a Server
	// constructed without WithDebriefs exposes none of the debrief tools, so the
	// existing surfaces keep their exact prior wiring. The hylla_debrief_run and
	// hylla_debrief_list tools are registered only when a recipe set is wired,
	// because there is nothing to run or list without one.
	recipes *debrief.RecipeSet

	// driftChecker is the cross-surface dependency drift boundary. It is
	// OPTIONAL: a Server constructed without WithDriftChecker exposes no
	// hylla_vuln_drift tool, so the existing surfaces keep their exact prior
	// wiring. The hylla_vuln_drift tool is registered only when a drift checker
	// is wired, because there is no dependency surface to JOIN without one.
	driftChecker ports.DriftChecker
}

// Option configures a Server at construction. Options are applied in order by
// NewServer after the required storage port is set.
type Option func(*Server)

// WithParser wires a ports.ParserPort so the Server also registers the
// hylla_ingest WRITE tool. Without it, the Server stays a READ-only adapter
// over StoragePort — the option is additive and changes none of the existing
// read-tool wiring when omitted. A nil parser is ignored (treated as absent) so
// the option is safe to pass unconditionally from a caller that may not have a
// parser wired.
func WithParser(parser ports.ParserPort) Option {
	return func(s *Server) {
		if parser != nil {
			s.parser = parser
		}
	}
}

// WithDebriefs wires a §6.13 debrief RecipeSet so the Server also registers the
// hylla_debrief_run and hylla_debrief_list tools (and their deprecated
// hylla_skill_run / hylla_skill_list aliases). Without it the Server exposes no
// debrief surface — the option is additive and changes none of the existing tool
// wiring when omitted. A nil recipe set is ignored (treated as absent) so the
// option is safe to pass unconditionally from a caller that may not have debriefs
// configured.
func WithDebriefs(recipes *debrief.RecipeSet) Option {
	return func(s *Server) {
		if recipes != nil {
			s.recipes = recipes
		}
	}
}

// WithSkills is a deprecated alias for WithDebriefs. It is preserved for
// backward compatibility during the staged skill→debrief migration.
//
// Deprecated: use WithDebriefs.
func WithSkills(recipes *debrief.RecipeSet) Option {
	return WithDebriefs(recipes)
}

// WithDriftChecker wires a ports.DriftChecker so the Server also registers the
// hylla_vuln_drift tool. Without it the Server exposes no drift surface — the
// option is additive and changes none of the existing tool wiring when omitted.
// A nil checker is ignored (treated as absent) so the option is safe to pass
// unconditionally from a caller that may not have a drift checker configured.
func WithDriftChecker(dc ports.DriftChecker) Option {
	return func(s *Server) {
		if dc != nil {
			s.driftChecker = dc
		}
	}
}

// NewServer constructs a Hylla MCP Server backed by the given StoragePort.
//
// It returns an error when storage is nil: a Server without a backing store
// could only answer every query with a failure, so we reject the degenerate
// construction up front rather than deferring the failure to every tool call
// (fail-loud per SPEC §2.10).
func NewServer(storage ports.StoragePort, opts ...Option) (*Server, error) {
	if storage == nil {
		return nil, fmt.Errorf("mcp: NewServer: storage must not be nil")
	}
	s := &Server{storage: storage}
	for _, opt := range opts {
		opt(s)
	}
	return s, nil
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
		Name: "hylla_neighbors",
		Description: "Traverse the graph from a node: return the edges incident " +
			"to node_id (and the de-duplicated neighbor node ids) scoped to a " +
			"specific artifact and branch. Requires artifact_id, branch, and " +
			"node_id; optional direction (out, in, or both — default both).",
	}, s.handleNeighbors)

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

	// The agent-driven enrichment tool-pair (§1.1.21) is registered
	// unconditionally: unlike hylla_ingest these need only the StoragePort — no
	// MCP-sampling capability — so a sampling-less MCP-client agent can pull a
	// node's enrichment context, submit grounded summaries bottom-up under the
	// child-completeness gate, and submit identified concepts for minting.
	sdkmcp.AddTool(srv, &sdkmcp.Tool{
		Name: "hylla_enrichment_context",
		Description: "Pull a node's enrichment context: its own text, its " +
			"CONTAINMENT children (id, kind, summary), and whether every child is " +
			"summarized yet (the bottom-up grounding gate). Requires artifact_id, " +
			"branch, and node_id.",
	}, s.handleEnrichmentContext)

	sdkmcp.AddTool(srv, &sdkmcp.Tool{
		Name: "hylla_submit_summary",
		Description: "Persist an agent-authored grounded summary onto a node. " +
			"Refused unless every CONTAINMENT child is summarized first (bottom-up " +
			"grounding gate). Requires artifact_id, branch, node_id, and a non-empty " +
			"summary.",
	}, s.handleSubmitSummary)

	sdkmcp.AddTool(srv, &sdkmcp.Tool{
		Name: "hylla_submit_concepts",
		Description: "Submit agent-identified cross-file concepts (label + node_ids) " +
			"so Hylla mints corpus-scope concept nodes and per-artifact 'expresses' " +
			"edges. Requires artifact_id, branch, and concepts.",
	}, s.handleSubmitConcepts)

	// The hylla_ingest WRITE tool is registered only when a parser is wired
	// (WithParser): it both runs the structural Runner and drives token-free
	// MCP-sampling enrichment, neither of which is meaningful without a parser.
	if s.parser != nil {
		sdkmcp.AddTool(srv, &sdkmcp.Tool{
			Name: "hylla_ingest",
			Description: "Ingest a repository at the given path under the scoped " +
				"artifact and branch, then enrich every node with an LLM summary " +
				"using the connecting client's MCP sampling capability (token-free; " +
				"no API key). Requires the client to advertise sampling.",
		}, s.handleIngest)

		// hylla_link_corpus is registered alongside hylla_ingest — both depend on
		// the same token-free MCP-sampling capability the parser-backed write path
		// implies. It judges cross-DOMAIN concept pairs for analogy (§1.1.21 killer
		// feature) and mints "analogous-to" edges; it fails loud at call time when
		// the client did not advertise sampling.
		sdkmcp.AddTool(srv, &sdkmcp.Tool{
			Name: "hylla_link_corpus",
			Description: "Link concepts that are the SAME DEEP IDEA across DIFFERENT " +
				"domains (e.g. biology 'entanglement' ↔ knot-theory 'linking number') " +
				"with LLM-judged 'analogous-to' edges, using the client's MCP sampling " +
				"capability (token-free; no API key). Optional domain filter. Requires " +
				"the client to advertise sampling.",
		}, s.handleLinkCorpus)
	}

	// The hylla_debrief_* tools are registered only when a recipe set is wired
	// (WithDebriefs): they run / list §6.13 deterministic debrief recipes, neither
	// of which is meaningful without a recipe set. Deprecated hylla_skill_* alias
	// tools are registered alongside so old clients keep working during migration.
	if s.recipes != nil {
		sdkmcp.AddTool(srv, &sdkmcp.Tool{
			Name: "hylla_debrief_run",
			Description: "Run a registered §6.13 debrief recipe over the scoped " +
				"artifact and branch. Class-A recipes return findings directly; " +
				"Class-B recipes return a gathered context bundle (question + items) " +
				"for the consumer's agent to judge — Hylla embeds no verdict. " +
				"Requires artifact_id, branch, and recipe.",
		}, s.handleDebriefRun)

		sdkmcp.AddTool(srv, &sdkmcp.Tool{
			Name: "hylla_debrief_list",
			Description: "List the registered §6.13 debrief recipe names, scoped to " +
				"a specific artifact and branch. Requires artifact_id and branch.",
		}, s.handleDebriefList)

		// Deprecated alias tools: same handlers, note in description for clients
		// that inspect metadata. Both resolve to identical behavior (alias gate).
		sdkmcp.AddTool(srv, &sdkmcp.Tool{
			Name: "hylla_skill_run",
			Description: "(deprecated alias for hylla_debrief_run) Run a registered " +
				"§6.13 debrief recipe over the scoped artifact and branch. Use " +
				"hylla_debrief_run instead.",
		}, s.handleDebriefRun)

		sdkmcp.AddTool(srv, &sdkmcp.Tool{
			Name: "hylla_skill_list",
			Description: "(deprecated alias for hylla_debrief_list) List the registered " +
				"§6.13 debrief recipe names, scoped to a specific artifact and branch. " +
				"Use hylla_debrief_list instead.",
		}, s.handleDebriefList)
	}

	// The hylla_vuln_drift tool is registered only when a drift checker is wired
	// (WithDriftChecker): it JOINs dep.* nodes across "manifest" and "lock"
	// surfaces to surface cross-surface version discrepancies — the vuln JOIN
	// differentiator. There is nothing to JOIN without a DriftChecker.
	if s.driftChecker != nil {
		sdkmcp.AddTool(srv, &sdkmcp.Tool{
			Name: "hylla_vuln_drift",
			Description: "Surface manifest-vs-lock dependency drift for an artifact: " +
				"JOINs dep.* nodes across the \"manifest\" and \"lock\" surfaces and " +
				"returns every version discrepancy (version-mismatch, missing-lock, " +
				"orphan-lock). This is the cross-surface vulnerability JOIN that " +
				"per-surface analysis misses. Requires artifact_id.",
		}, s.handleVulnDrift)
	}

	return srv
}

// newRunner builds the structural ingest Runner from the Server's injected
// parser and storage ports. It is a thin constructor extracted so the ingest
// handler stays focused on enrichment wiring; it panics only via NewRunner's
// own nil-port guards, which cannot trigger here because the tool is registered
// only when parser is non-nil and storage is required at NewServer.
func (s *Server) newRunner() *ingest.Runner {
	return ingest.NewRunner(s.parser, s.storage)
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
