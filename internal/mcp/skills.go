package mcp

import (
	"context"
	"errors"
	"fmt"

	sdkmcp "github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/lang"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/skill"
)

// ErrClassAUnsupported is returned (wrapped) when a Class-A (deterministic)
// recipe is run against the MCP skill surface. Class-A recipes require parsed
// source files (§6.12 checks consume lang.AnalysisInput.Files) but the MCP
// scope query is backed by the structural graph, which holds node summaries —
// NOT raw parsed files. Running Class-A checks with an empty Files slice yields
// zero findings with no error: a silent-fail that violates SPEC §1.1.5
// (fail-loud). Inspect with errors.Is.
var ErrClassAUnsupported = errors.New("class-A file-based checks unsupported over the MCP skill surface")

// skillListInput is the typed input for the hylla_skill_list tool. Listing the
// registered recipes is scope-gated like every other tool (§1.1.16): the recipe
// set is small but the call still requires (artifact_id, branch) so the wire
// surface is uniform and an unscoped call is refused.
type skillListInput struct {
	scope
}

// skillListOutput reports the registered recipe names so a consumer can pick a
// recipe to run.
type skillListOutput struct {
	// Recipes are the registered recipe names in sorted order.
	Recipes []string `json:"recipes"`
}

// handleSkillList serves hylla_skill_list. It enforces the scope gate and
// returns the names of the recipes registered via WithSkills. It fails loud when
// no recipe set is wired rather than returning an empty list that masks the
// missing configuration.
func (s *Server) handleSkillList(
	_ context.Context,
	_ *sdkmcp.CallToolRequest,
	in skillListInput,
) (*sdkmcp.CallToolResult, skillListOutput, error) {
	if err := in.validate(); err != nil {
		return nil, skillListOutput{}, err
	}
	if s.recipes == nil {
		return nil, skillListOutput{}, fmt.Errorf("mcp: hylla_skill_list: no recipes configured")
	}
	return nil, skillListOutput{Recipes: s.recipes.Names()}, nil
}

// skillRunInput is the typed input for the hylla_skill_run tool. It embeds the
// mandatory scope gate (the artifact/branch the recipe gathers context from) and
// names the recipe to run.
type skillRunInput struct {
	scope
	// Recipe is the registered recipe name to run. Required.
	Recipe string `json:"recipe" jsonschema:"the registered skill recipe name to run (required)"`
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

// contextItemView is the MCP-facing projection of a skill.ContextItem — one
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

// skillRunOutput is the structured output for the hylla_skill_run tool. It is a
// discriminated union mirroring skill.SkillResult: Class A carries Findings
// directly; Class B carries the gathered context Bundle (the question + items +
// elision) and NEVER an LLM judgment (§1.1.20).
type skillRunOutput struct {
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
}

// handleSkillRun serves hylla_skill_run. It enforces the scope gate, looks the
// recipe up in the wired set, builds a per-call storage-backed Engine scoped to
// the requested (artifact_id, branch), runs the recipe, and projects the
// SkillResult into the wire shape. For Class B it returns the gathered context
// bundle verbatim — Hylla embeds NO verdict (§1.1.20).
func (s *Server) handleSkillRun(
	ctx context.Context,
	_ *sdkmcp.CallToolRequest,
	in skillRunInput,
) (*sdkmcp.CallToolResult, skillRunOutput, error) {
	if err := in.validate(); err != nil {
		return nil, skillRunOutput{}, err
	}
	if in.Recipe == "" {
		return nil, skillRunOutput{}, fmt.Errorf("mcp: hylla_skill_run: recipe is required")
	}
	if s.recipes == nil {
		return nil, skillRunOutput{}, fmt.Errorf("mcp: hylla_skill_run: no recipes configured")
	}

	recipe, err := s.recipes.Get(in.Recipe)
	if err != nil {
		return nil, skillRunOutput{}, fmt.Errorf("mcp: hylla_skill_run: %w", err)
	}

	// Class-A (deterministic) recipes require parsed source files fed to the
	// §6.12 check pipeline (lang.AnalysisInput.Files). The storageScopeQuery
	// seam is backed by the structural graph — it holds node summaries, NOT raw
	// parsed files — so Scope.Files is always empty here. Running Class-A checks
	// with zero files would silently produce zero findings, a SPEC §1.1.5
	// silent-fail. Fail loud instead; a future slice may inject a parser seam.
	if recipe.Class == skill.RecipeClassDeterministic {
		return nil, skillRunOutput{}, fmt.Errorf("mcp: hylla_skill_run: recipe %q: %w", recipe.Name, ErrClassAUnsupported)
	}

	// The scope query is scoped to THIS call's (artifact_id, branch): the recipe
	// names a scope key, but the artifact/branch come from the tool input so the
	// graph read stays scope-gated (§1.1.16) to exactly what the caller asked for.
	engine, err := skill.NewEngine(&storageScopeQuery{storage: s.storage, ref: in.ref()})
	if err != nil {
		return nil, skillRunOutput{}, fmt.Errorf("mcp: hylla_skill_run: %w", err)
	}

	res, err := engine.Run(ctx, recipe)
	if err != nil {
		return nil, skillRunOutput{}, fmt.Errorf("mcp: hylla_skill_run: %w", err)
	}
	return nil, newSkillRunOutput(res), nil
}

// newSkillRunOutput projects a skill.SkillResult into the MCP wire shape,
// preserving the Class-A/Class-B discrimination.
func newSkillRunOutput(res skill.SkillResult) skillRunOutput {
	out := skillRunOutput{Recipe: res.Recipe, Class: string(res.Class)}
	switch res.Class {
	case skill.RecipeClassDeterministic:
		for _, f := range res.Findings {
			out.Findings = append(out.Findings, newFindingView(f))
		}
	case skill.RecipeClassSemantic:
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
	return out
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

// storageScopeQuery is the skill.ScopeQuery seam backed by the StoragePort,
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
// (unknown scope) and is refused with a wrapped skill.ErrUnknownScope per the
// ScopeQuery contract (SPEC §1.1.5).
const scopeKeyArtifact = "artifact"

// Gather resolves scopeKey to the working set for the bound artifact ref. It
// validates the key against the single recognised value ("artifact"); an unknown
// key returns a wrapped skill.ErrUnknownScope immediately rather than silently
// yielding a mismatched artifact read. It honours ctx cancellation via the
// underlying QueryNodes call.
func (q *storageScopeQuery) Gather(ctx context.Context, scopeKey string) (skill.Scope, error) {
	if scopeKey != scopeKeyArtifact {
		return skill.Scope{}, fmt.Errorf("mcp: scope query: scope key %q: %w", scopeKey, skill.ErrUnknownScope)
	}
	nodes, err := q.storage.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: q.ref})
	if err != nil {
		return skill.Scope{}, fmt.Errorf("mcp: scope query: %w", err)
	}
	items := make([]skill.ContextItem, 0, len(nodes))
	for _, n := range nodes {
		items = append(items, skill.ContextItem{
			NodeID:       n.Core.ID,
			Evidence:     n.Core.Summary,
			ApproxTokens: approxTokens(n.Core.Summary),
		})
	}
	return skill.Scope{ContextItems: items}, nil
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
var _ skill.ScopeQuery = (*storageScopeQuery)(nil)
