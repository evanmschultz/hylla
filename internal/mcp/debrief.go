package mcp

import (
	"context"
	"errors"
	"fmt"

	sdkmcp "github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/debrief"
	"github.com/evanmschultz/hylla/internal/lang"
	"github.com/evanmschultz/hylla/internal/ports"
)

// ErrClassAUnsupported is returned (wrapped) when a Class-A (deterministic)
// recipe is run against the MCP debrief surface. Class-A recipes require parsed
// source files (§6.12 checks consume lang.AnalysisInput.Files) but the MCP
// scope query is backed by the structural graph, which holds node summaries —
// NOT raw parsed files. Running Class-A checks with an empty Files slice yields
// zero findings with no error: a silent-fail that violates SPEC §1.1.5
// (fail-loud). Inspect with errors.Is.
var ErrClassAUnsupported = errors.New("class-A file-based checks unsupported over the MCP debrief surface")

// debriefListInput is the typed input for the hylla_debrief_list tool. Listing
// the registered recipes is scope-gated like every other tool (§1.1.16): the
// recipe set is small but the call still requires (artifact_id, branch) so the
// wire surface is uniform and an unscoped call is refused.
type debriefListInput struct {
	scope
}

// debriefListOutput reports the registered recipe names so a consumer can pick a
// recipe to run.
type debriefListOutput struct {
	// Recipes are the registered recipe names in sorted order.
	Recipes []string `json:"recipes"`
}

// handleDebriefList serves hylla_debrief_list (and the deprecated alias
// hylla_skill_list). It enforces the scope gate and returns the names of the
// recipes registered via WithDebriefs. It fails loud when no recipe set is wired
// rather than returning an empty list that masks the missing configuration.
func (s *Server) handleDebriefList(
	_ context.Context,
	_ *sdkmcp.CallToolRequest,
	in debriefListInput,
) (*sdkmcp.CallToolResult, debriefListOutput, error) {
	if err := in.validate(); err != nil {
		return nil, debriefListOutput{}, err
	}
	if s.recipes == nil {
		return nil, debriefListOutput{}, fmt.Errorf("mcp: hylla_debrief_list: no recipes configured")
	}
	return nil, debriefListOutput{Recipes: s.recipes.Names()}, nil
}

// debriefRunInput is the typed input for the hylla_debrief_run tool. It embeds
// the mandatory scope gate (the artifact/branch the recipe gathers context from)
// and names the recipe to run.
type debriefRunInput struct {
	scope
	// Recipe is the registered recipe name to run. Required.
	Recipe string `json:"recipe" jsonschema:"the registered debrief recipe name to run (required)"`
	// StartNode is the node id a NEIGHBORHOOD-scope recipe begins its bounded
	// multi-hop BFS from. Required when the recipe's scope is "neighborhood";
	// ignored for flat artifact-wide scopes.
	StartNode string `json:"start_node,omitempty" jsonschema:"start node id for a neighborhood-scope recipe (required for scope=neighborhood)"`
}

// findingView is the MCP-facing projection of a lang.Finding — the §6.12
// diagnostic an agent needs (rule, message, evidence, file) without the
// byte-region locator internals. A dedicated view keeps the wire shape decoupled
// from the in-process Finding DTO.
type findingView struct {
	// Rule names the §6.12 check that produced the finding.
	Rule string `json:"rule"`
	// Message is the human-readable finding explanation.
	Message string `json:"message"`
	// Reasons is the ordered evidence chain that justifies the finding.
	Reasons []string `json:"reasons,omitempty"`
	// FilePath is the source site of the finding, if any.
	FilePath string `json:"file_path,omitempty"`
}

// contextItemView is the MCP-facing projection of a debrief.ContextItem — one
// compact Class-B context fragment (node-ref + evidence + token cost), never a
// judgment.
type contextItemView struct {
	// NodeID references the graph node this fragment came from.
	NodeID string `json:"node_id"`
	// Evidence is the minimal evidence text for this fragment.
	Evidence string `json:"evidence"`
	// ApproxTokens is the approximate token cost of this fragment.
	ApproxTokens int `json:"approx_tokens"`
}

// debriefRunOutput is the structured output for the hylla_debrief_run tool. It
// is a discriminated union mirroring debrief.DebriefResult: Class A carries
// Findings directly; Class B carries the gathered context Bundle (the question +
// items + elision) and NEVER an LLM judgment (§1.1.20).
type debriefRunOutput struct {
	// Recipe echoes the recipe name that produced this result.
	Recipe string `json:"recipe"`
	// Class is the recipe's finding class ("A" deterministic / "B" semantic).
	Class string `json:"class"`
	// Findings is the Class-A §6.12 finding set (omitted for Class B).
	Findings []findingView `json:"findings,omitempty"`
	// Question is the Class-B prompt for the consumer's agent (omitted for Class A).
	Question string `json:"question,omitempty"`
	// Items are the Class-B context fragments within budget (omitted for Class A).
	Items []contextItemView `json:"items,omitempty"`
	// Elided is the number of Class-B context items the budget forced out.
	Elided int `json:"elided,omitempty"`
	// GraphGroup is the connected investigation subgraph a NEIGHBORHOOD-scope run
	// pulled (omitted/zero for flat scopes).
	GraphGroup graphGroupView `json:"graph_group,omitempty"`
	// SuggestedNext are the DETERMINISTIC suggested_next leads Hylla projected over
	// the group (omitted for flat scopes). HYLLA-DETERMINISTIC, never agent-derived.
	SuggestedNext []suggestionView `json:"suggested_next,omitempty"`
	// Unknowns are the explicit gaps the pull could not resolve (omitted when none).
	Unknowns []string `json:"unknowns,omitempty"`
}

// graphGroupView is the MCP-facing projection of a debrief.GraphGroup — the
// connected investigation subgraph (nodes + connecting edges) a neighborhood pull
// returned, deterministically ordered.
type graphGroupView struct {
	// Nodes are the group's nodes in id-sorted order.
	Nodes []groupNodeView `json:"nodes,omitempty"`
	// Edges are the group's connecting edges in deterministic order.
	Edges []groupEdgeView `json:"edges,omitempty"`
}

// groupNodeView is the MCP-facing projection of a debrief.GroupNode.
type groupNodeView struct {
	ID               string `json:"id"`
	Kind             string `json:"kind"`
	Summary          string `json:"summary,omitempty"`
	EnrichmentStatus string `json:"enrichment_status,omitempty"`
}

// groupEdgeView is the MCP-facing projection of a debrief.GroupEdge.
type groupEdgeView struct {
	Source         string `json:"source"`
	Target         string `json:"target"`
	RelationKind   string `json:"relation_kind"`
	ConfidenceTier string `json:"confidence_tier,omitempty"`
}

// suggestionView is the MCP-facing projection of a debrief.Suggestion — a node id
// plus the fixed, auditable reason Hylla flagged it.
type suggestionView struct {
	NodeID string `json:"node_id"`
	Reason string `json:"reason"`
}

// handleDebriefRun serves hylla_debrief_run (and the deprecated alias
// hylla_skill_run). It enforces the scope gate, looks the recipe up in the wired
// set, builds a per-call storage-backed Engine scoped to the requested
// (artifact_id, branch), runs the recipe, and projects the DebriefResult into
// the wire shape. For Class B it returns the gathered context bundle verbatim —
// Hylla embeds NO verdict (§1.1.20).
func (s *Server) handleDebriefRun(
	ctx context.Context,
	_ *sdkmcp.CallToolRequest,
	in debriefRunInput,
) (*sdkmcp.CallToolResult, debriefRunOutput, error) {
	if err := in.validate(); err != nil {
		return nil, debriefRunOutput{}, err
	}
	if in.Recipe == "" {
		return nil, debriefRunOutput{}, fmt.Errorf("mcp: hylla_debrief_run: recipe is required")
	}
	if s.recipes == nil {
		return nil, debriefRunOutput{}, fmt.Errorf("mcp: hylla_debrief_run: no recipes configured")
	}

	recipe, err := s.recipes.Get(in.Recipe)
	if err != nil {
		return nil, debriefRunOutput{}, fmt.Errorf("mcp: hylla_debrief_run: %w", err)
	}

	// Class-A (deterministic §6.12) recipes require parsed source files fed to the
	// check pipeline (lang.AnalysisInput.Files). Only the parserScopeQuery seam can
	// supply Scope.Files; the graph-only storageScopeQuery holds node summaries, not
	// raw parsed source. So when NO parser is wired (WithParser omitted), running a
	// Class-A recipe would silently produce zero findings — a SPEC §1.1.5 silent-fail.
	// Fail loud instead: Class-A is unsupported without a parser.
	if s.parser == nil && recipe.Class == debrief.RecipeClassDeterministic {
		return nil, debriefRunOutput{}, fmt.Errorf("mcp: hylla_debrief_run: recipe %q: %w", recipe.Name, ErrClassAUnsupported)
	}

	// The scope query is scoped to THIS call's (artifact_id, branch): the recipe
	// names a scope key, but the artifact/branch come from the tool input so the
	// graph read stays scope-gated (§1.1.16) to exactly what the caller asked for.
	// When a parser is wired, use the parser-backed seam (Scope.Files populated,
	// so Class-A checks actually fire) and construct the Engine WITH the §6.12
	// analyzer set — currently the Go analyzer (the MVP analyzer registry). Without
	// a parser the graph-only seam suffices for the Class-B recipes that remain.
	var (
		scopeQuery debrief.ScopeQuery
		analyzers  []lang.Analyzer
	)
	switch {
	case recipe.Scope == scopeKeyNeighborhood:
		// A NEIGHBORHOOD recipe walks the graph from a start symbol — it needs no
		// parser (it reads node summaries, not raw files) but DOES need a start
		// node from the tool input.
		if in.StartNode == "" {
			return nil, debriefRunOutput{}, fmt.Errorf(
				"mcp: hylla_debrief_run: recipe %q: scope %q requires a start_node", recipe.Name, recipe.Scope)
		}
		scopeQuery = &neighborhoodScopeQuery{srv: s, ref: in.ref()}
	case s.parser != nil:
		scopeQuery = &parserScopeQuery{storage: s.storage, parser: s.parser, ref: in.ref()}
		analyzers = []lang.Analyzer{lang.NewGoAnalyzer()}
	default:
		scopeQuery = &storageScopeQuery{storage: s.storage, ref: in.ref()}
	}

	engine, err := debrief.NewEngine(scopeQuery, analyzers...)
	if err != nil {
		return nil, debriefRunOutput{}, fmt.Errorf("mcp: hylla_debrief_run: %w", err)
	}

	// Thread the per-call traversal request through. For flat scopes the recipe's
	// Scope key alone resolves the working set (StartNode is empty); for a
	// neighborhood scope the start node + sane default bounds drive the BFS.
	res, err := engine.RunWith(ctx, recipe, debrief.ScopeRequest{
		Key:         recipe.Scope,
		StartNodeID: in.StartNode,
	})
	if err != nil {
		return nil, debriefRunOutput{}, fmt.Errorf("mcp: hylla_debrief_run: %w", err)
	}
	return nil, newDebriefRunOutput(res), nil
}

// newDebriefRunOutput projects a debrief.DebriefResult into the MCP wire shape,
// preserving the Class-A/Class-B discrimination.
func newDebriefRunOutput(res debrief.DebriefResult) debriefRunOutput {
	out := debriefRunOutput{Recipe: res.Recipe, Class: string(res.Class)}
	switch res.Class {
	case debrief.RecipeClassDeterministic:
		for _, f := range res.Findings {
			out.Findings = append(out.Findings, newFindingView(f))
		}
	case debrief.RecipeClassSemantic:
		out.Question = res.Bundle.Question
		for _, it := range res.Bundle.Items {
			out.Items = append(out.Items, contextItemView{
				NodeID:       it.NodeID,
				Evidence:     it.Evidence,
				ApproxTokens: it.ApproxTokens,
			})
		}
		out.Elided = res.Bundle.Elision.Elided
	}
	out.GraphGroup = newGraphGroupView(res.Group)
	for _, sg := range res.Suggested {
		out.SuggestedNext = append(out.SuggestedNext, suggestionView{
			NodeID: sg.NodeID,
			Reason: string(sg.Reason),
		})
	}
	out.Unknowns = res.Unknowns
	return out
}

// newGraphGroupView projects a debrief.GraphGroup into its MCP wire view. The
// connected investigation subgraph travels alongside the class-specific payload
// so a NEIGHBORHOOD run returns the CONNECTED group, not just flat findings.
func newGraphGroupView(g debrief.GraphGroup) graphGroupView {
	var view graphGroupView
	for _, n := range g.Nodes {
		view.Nodes = append(view.Nodes, groupNodeView{
			ID:               n.ID,
			Kind:             n.Kind,
			Summary:          n.Summary,
			EnrichmentStatus: n.EnrichmentStatus,
		})
	}
	for _, e := range g.Edges {
		view.Edges = append(view.Edges, groupEdgeView{
			Source:         e.Source,
			Target:         e.Target,
			RelationKind:   e.RelationKind,
			ConfidenceTier: e.ConfidenceTier,
		})
	}
	return view
}

// newFindingView projects a lang.Finding into its MCP wire view.
func newFindingView(f lang.Finding) findingView {
	return findingView{
		Rule:     f.Rule,
		Message:  f.Message,
		Reasons:  f.Reasons,
		FilePath: f.Location.FilePath,
	}
}

// storageScopeQuery is the debrief.ScopeQuery seam backed by the StoragePort,
// bound to one (artifact_id, branch). It gathers the artifact's nodes and
// projects each enriched node into a Class-B ContextItem (node-ref + summary
// evidence) per §6.13 "compact structured output". It is deliberately the
// minimal seam: it embeds NO judgment (§1.1.20) and runs no checks — the Engine
// owns Class-A check execution; this query only supplies the working set.
type storageScopeQuery struct {
	storage ports.StoragePort
	ref     core.ArtifactRef
}

// scopeKeyArtifact is the only scope key the storageScopeQuery recognises. It
// maps to "all structural nodes for the bound artifact ref" — the graph-backed
// working set this seam can provide. Any other key is a configuration error
// (unknown scope) and is refused with a wrapped debrief.ErrUnknownScope per the
// ScopeQuery contract (SPEC §1.1.5).
const scopeKeyArtifact = "artifact"

// Gather resolves scopeKey to the working set for the bound artifact ref. It
// validates the key against the single recognised value ("artifact"); an unknown
// key returns a wrapped debrief.ErrUnknownScope immediately rather than silently
// yielding a mismatched artifact read. It honours ctx cancellation via the
// underlying QueryNodes call.
func (q *storageScopeQuery) Gather(ctx context.Context, req debrief.ScopeRequest) (debrief.Scope, error) {
	if req.Key != scopeKeyArtifact {
		return debrief.Scope{}, fmt.Errorf("mcp: scope query: scope key %q: %w", req.Key, debrief.ErrUnknownScope)
	}
	nodes, err := q.storage.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: q.ref})
	if err != nil {
		return debrief.Scope{}, fmt.Errorf("mcp: scope query: %w", err)
	}
	return debrief.Scope{ContextItems: contextItemsFromNodes(nodes)}, nil
}

// contextItemsFromNodes projects graph nodes into the Class-B context items the
// Engine bundles (§6.13 compact structured output: node-ref + summary evidence +
// token cost). It is the single shared projection used by BOTH the graph-only
// storageScopeQuery and the parser-backed parserScopeQuery, so Class-B recipes
// produce identical bundles regardless of which scope seam ran.
func contextItemsFromNodes(nodes []ports.Node) []debrief.ContextItem {
	items := make([]debrief.ContextItem, 0, len(nodes))
	for _, n := range nodes {
		items = append(items, debrief.ContextItem{
			NodeID:       n.Core.ID,
			Evidence:     n.Core.Summary,
			ApproxTokens: approxTokens(n.Core.Summary),
		})
	}
	return items
}

// approxTokens is a coarse token estimate (~4 chars/token) for budget
// accounting. It returns at least 1 for any non-empty text so a fragment never
// costs zero and silently evades the budget.
func approxTokens(text string) int {
	if text == "" {
		return 0
	}
	if t := len(text) / 4; t > 0 {
		return t
	}
	return 1
}

// ensure storageScopeQuery satisfies the ScopeQuery seam at compile time.
var _ debrief.ScopeQuery = (*storageScopeQuery)(nil)

// parserScopeQuery is the debrief.ScopeQuery seam used when the Server has a
// parser wired (WithParser). Unlike storageScopeQuery — which can only project
// node summaries into Class-B context items — it ALSO resolves each code node's
// source file path and parses those files into Scope.Files, so the Class-A
// (deterministic §6.12) check pipeline has real parsed input to analyze.
//
// It populates BOTH Scope.Files (for Class-A checks) and Scope.ContextItems
// (for Class-B bundles), so a single seam serves every recipe class. It embeds
// NO judgment (§1.1.20) and runs no checks — the Engine owns check execution;
// this query only supplies the working set.
type parserScopeQuery struct {
	storage ports.StoragePort
	parser  ports.ParserPort
	ref     core.ArtifactRef
}

// Gather resolves scopeKey to the parser-backed working set for the bound
// artifact ref. It validates the key against the single recognised value
// ("artifact") exactly as storageScopeQuery does — an unknown key returns a
// wrapped debrief.ErrUnknownScope rather than silently gathering a mismatched
// scope. It queries the artifact's nodes, collects the UNIQUE non-empty
// NodeCore.FilePath values (doc/concept nodes carry no path and are skipped;
// the path is an OS filesystem path, NOT an LSP URI, per §6.7.5 — exactly what
// ParserPort.ParseFiles requires), parses those files into Scope.Files, and
// projects every node into Scope.ContextItems for Class-B reuse. It honours ctx
// cancellation via the underlying QueryNodes / ParseFiles calls.
func (q *parserScopeQuery) Gather(ctx context.Context, req debrief.ScopeRequest) (debrief.Scope, error) {
	if req.Key != scopeKeyArtifact {
		return debrief.Scope{}, fmt.Errorf("mcp: scope query: scope key %q: %w", req.Key, debrief.ErrUnknownScope)
	}
	nodes, err := q.storage.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: q.ref})
	if err != nil {
		return debrief.Scope{}, fmt.Errorf("mcp: scope query: %w", err)
	}

	paths := uniqueFilePaths(nodes)
	var files []ports.ParsedFile
	if len(paths) > 0 {
		files, err = q.parser.ParseFiles(ctx, paths)
		if err != nil {
			return debrief.Scope{}, fmt.Errorf("mcp: scope query: parse files: %w", err)
		}
	}

	return debrief.Scope{
		Files:        files,
		ContextItems: contextItemsFromNodes(nodes),
	}, nil
}

// uniqueFilePaths collects the de-duplicated, non-empty NodeCore.FilePath values
// from nodes, preserving first-seen order so ParseFiles is called with a stable,
// minimal path set. Nodes without a file path (doc/concept/paper nodes) are
// skipped — passing an empty path to the parser would be a fail-loud filesystem
// error, and there is no source region to analyze.
func uniqueFilePaths(nodes []ports.Node) []string {
	seen := make(map[string]bool, len(nodes))
	paths := make([]string, 0, len(nodes))
	for _, n := range nodes {
		p := n.Core.FilePath
		if p == "" || seen[p] {
			continue
		}
		seen[p] = true
		paths = append(paths, p)
	}
	return paths
}

// ensure parserScopeQuery satisfies the ScopeQuery seam at compile time.
var _ debrief.ScopeQuery = (*parserScopeQuery)(nil)
