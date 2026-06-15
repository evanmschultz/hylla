package debrief

import (
	"context"
	"errors"
	"fmt"

	"github.com/evanmschultz/hylla/internal/check"
	"github.com/evanmschultz/hylla/internal/lang"
	"github.com/evanmschultz/hylla/internal/ports"
)

// ErrUnknownRecipe is returned (wrapped) when a recipe name is not registered
// in the RecipeSet the Engine runs against. Inspect with errors.Is.
var ErrUnknownRecipe = errors.New("unknown recipe")

// ErrUnknownScope is returned (wrapped) when a recipe's Scope key cannot be
// resolved by the injected ScopeQuery. A recipe naming a scope the query seam
// does not know about is a configuration error, surfaced loud (SPEC §1.1.5).
// Inspect with errors.Is.
var ErrUnknownScope = errors.New("unknown scope")

// ScopeRequest is the per-Run request the Engine hands its ScopeQuery seam. It
// carries the recipe's static Scope key PLUS the per-call traversal parameters
// a graph-walking scope (the NEIGHBORHOOD mode) needs: a start node and the
// bounds on the bounded multi-hop pull. Flat artifact-wide scopes ignore the
// traversal fields and key only on Key, so the request is backward-compatible
// with every existing seam (design-doc §6/§7 bounded-neighborhood pull).
type ScopeRequest struct {
	// Key is the recipe's Scope key — the seam resolves it to a working set or
	// returns a wrapped ErrUnknownScope. Required.
	Key string

	// StartNodeID is the symbol the neighborhood BFS starts from. Required for
	// graph-walking scopes (NEIGHBORHOOD); ignored by flat artifact-wide scopes.
	StartNodeID string

	// MaxHops bounds the BFS depth from StartNodeID (a §7 bounded multi-hop
	// pull). Zero or negative means the seam applies its own sane default;
	// ignored by flat scopes.
	MaxHops int

	// MaxNodes caps the total nodes the neighborhood accumulates so an
	// unbounded fan-out cannot blow the budget. Zero or negative means the seam
	// applies its own sane default; ignored by flat scopes.
	MaxNodes int
}

// Scope is the working set the Engine gathers for a recipe before running its
// checks. It is the deterministic, server-side scope-gated (§1.1.16) slice the
// recipe declared — NOT the whole graph. The Engine feeds Files to the §6.12
// check pipeline and uses ContextItems to build the Class-B context bundle.
type Scope struct {
	// Files are the parsed source files in scope, fed verbatim to the §6.12
	// check pipeline as the lang.AnalysisInput corpus. May be empty (a scope
	// with no files yields no Class-A findings).
	Files []ports.ParsedFile

	// ContextItems are the compact, ordered context fragments the recipe
	// gathered for a Class-B bundle (the suspect subgraph, call paths, related
	// findings — §6.13). Each carries an approximate token cost so the Engine
	// can enforce the recipe's budget and report elision. Unused for Class A.
	ContextItems []ContextItem

	// Group is the connected investigation subgraph a graph-walking scope
	// (NEIGHBORHOOD mode) accumulated during its bounded BFS. It is the zero
	// value for flat artifact-wide scopes, which gather no graph structure. The
	// Engine carries it through onto DebriefResult.Group so a debrief returns a
	// CONNECTED group, not just flat findings (design-doc §6/§7).
	Group GraphGroup
}

// ContextItem is one compact fragment of a Class-B context bundle (SPEC §6.13:
// "{node_id, span, verdict, evidence_ref} over prose"). It carries a node
// reference, a short evidence string, and an approximate token cost the Engine
// uses to enforce the recipe's TokenBudget.
type ContextItem struct {
	// NodeID references the graph node this fragment came from (§6.13 compact
	// structured output: node-refs over inlined full content).
	NodeID string

	// Evidence is the minimal evidence text for this fragment (a span summary,
	// a call-path edge). NOT a full-file dump (§6.13 anti-overload contract).
	Evidence string

	// ApproxTokens is the approximate token cost of this fragment, used by the
	// Engine to enforce the recipe's TokenBudget. The caller (the query seam)
	// supplies it; the Engine treats it as opaque, summing it against the
	// budget. Must be >= 0.
	ApproxTokens int
}

// ScopeQuery is the Engine's injected scope-gathering seam (SPEC §6.13: "a
// ports query seam you define — do NOT call DGraph directly"). Given a recipe's
// Scope key, an implementation returns the deterministic, scope-gated working
// set. The production implementation reads the graph via StoragePort; tests
// supply a fake. Implementations MUST fail loud (return a wrapped
// ErrUnknownScope) for a scope key they do not recognize, never an empty Scope.
//
// Concurrency: the Engine calls Gather once per Run; implementations should be
// safe for concurrent Run calls per §1.1.17.
type ScopeQuery interface {
	// Gather resolves req.Key to the recipe's working set. A graph-walking seam
	// additionally honours req.StartNodeID / req.MaxHops / req.MaxNodes to pull a
	// bounded neighborhood; flat seams ignore them. It must return a wrapped
	// ErrUnknownScope for an unrecognized key. ctx carries cancellation;
	// implementations must honour ctx.Done().
	Gather(ctx context.Context, req ScopeRequest) (Scope, error)
}

// DebriefResult is the deterministic output of running a recipe (SPEC §6.13
// "output shape"). It is a discriminated union over the recipe's class:
//
//   - Class A: Findings carries the §6.12 findings the recipe's checks produced;
//     Bundle is the zero value.
//   - Class B: Bundle carries the minimal context bundle + the question for the
//     consumer's agent; Findings is nil. Hylla embeds NO verdict (§1.1.20).
//
// Class is always set so callers branch deterministically without inspecting
// which field is populated.
type DebriefResult struct {
	// Recipe is the name of the recipe that produced this result.
	Recipe string

	// Class echoes the recipe's finding class so callers branch on it directly.
	Class RecipeClass

	// Findings is the Class-A §6.12 finding set (nil for Class B).
	Findings []lang.Finding

	// Bundle is the Class-B context bundle (zero value for Class A).
	Bundle ContextBundle

	// Group is the connected investigation subgraph the scope query pulled (the
	// NEIGHBORHOOD mode). Zero value for flat scopes. Carried through from the
	// gathered Scope so a debrief run returns a CONNECTED group.
	Group GraphGroup

	// Suggested are the DETERMINISTIC suggested_next leads Hylla projected over
	// Group (high-fan-in / unenriched / cross-artifact-concept / unconfirmed-edge
	// neighbors). HYLLA-DETERMINISTIC, never agent-derived (design-doc §6/§7).
	// Nil for flat scopes.
	Suggested []Suggestion

	// Unknowns are the explicit gaps Hylla could not resolve during the pull
	// (e.g. a neighbor id with no readable node). Surfaced so the consumer's
	// agent reasons over a HONEST group, never a silently-pruned one.
	Unknowns []string
}

// ContextBundle is the Class-B deterministic context payload the consumer's
// agent reasons over (SPEC §6.13 / §1.1.20). It carries the question, the
// budget-respecting context items, and an explicit elision report — Hylla never
// silently truncates (SPEC §6.13 "reports what was elided").
type ContextBundle struct {
	// Question is the recipe's Class-B prompt the consumer's agent answers.
	Question string

	// Items are the context fragments that fit within the recipe's TokenBudget,
	// in the order the scope query produced them.
	Items []ContextItem

	// Elision reports what the budget forced out of the bundle. When nothing was
	// elided, Elided is zero and the bundle is complete.
	Elision Elision
}

// Elision is the §6.13 explicit account of what the token budget forced out of
// a Class-B bundle. A zero Elision means the full gathered context fit.
type Elision struct {
	// Elided is the number of context items dropped because they did not fit
	// within the recipe's TokenBudget. Zero means nothing was elided.
	Elided int

	// BudgetTokens is the recipe's MaxTokens budget that the items were measured
	// against (echoed so the report is self-describing).
	BudgetTokens int

	// UsedTokens is the summed ApproxTokens of the items that fit.
	UsedTokens int
}

// Engine runs §6.13 recipes deterministically. It composes a ScopeQuery (the
// scope-gathering seam) with a set of per-language lang.Analyzers (the §6.12
// check implementations). It holds no mutable state and is safe for concurrent
// Run calls when its ScopeQuery and Analyzers are concurrency-safe.
type Engine struct {
	scope     ScopeQuery
	pipeline  *check.Pipeline
	analyzers []lang.Analyzer
}

// NewEngine constructs an Engine that gathers scope via scope and runs the
// §6.12 checks via the supplied analyzers. It fails loud (SPEC §1.1.5) if scope
// is nil or any analyzer is nil — a nil dependency is a caller programming
// error.
//
// Passing zero analyzers is permitted: a Class-A recipe run against an Engine
// with no analyzers produces an empty finding set (the correct degenerate
// behaviour), and Class-B recipes never run checks.
func NewEngine(scope ScopeQuery, analyzers ...lang.Analyzer) (*Engine, error) {
	if scope == nil {
		return nil, fmt.Errorf("debrief: NewEngine: scope query must not be nil")
	}
	p, err := check.NewPipeline(analyzers...)
	if err != nil {
		return nil, fmt.Errorf("debrief: NewEngine: %w", err)
	}
	cp := make([]lang.Analyzer, len(analyzers))
	copy(cp, analyzers)
	return &Engine{scope: scope, pipeline: p, analyzers: cp}, nil
}

// Run executes recipe deterministically and returns its DebriefResult. The recipe
// is re-validated first (defence in depth: a recipe may reach Run from a path
// that bypassed RecipeSet construction). The Engine then gathers the recipe's
// scope via the injected query seam and branches on the recipe's class:
//
//   - Class A: run the recipe's named §6.12 checks over the gathered files and
//     return the findings directly — no model.
//   - Class B: build the minimal context bundle from the gathered context items,
//     enforce the recipe's token budget (reporting elision), and return the
//     bundle + the question. Hylla renders NO verdict (SPEC §1.1.20).
//
// Fail-loud: an invalid recipe, an unknown scope, or an unknown check category
// aborts with a wrapped error — never a partial or silently-degraded result.
func (e *Engine) Run(ctx context.Context, recipe Recipe) (DebriefResult, error) {
	return e.RunWith(ctx, recipe, ScopeRequest{Key: recipe.Scope})
}

// RunWith executes recipe like Run but lets the caller supply the per-call
// ScopeRequest — the start node and BFS bounds a graph-walking (NEIGHBORHOOD)
// scope needs. req.Key is overwritten with the recipe's Scope so the recipe
// stays authoritative over WHICH scope resolves; the caller controls only the
// per-call traversal parameters (StartNodeID / MaxHops / MaxNodes). Run is the
// degenerate case (a zero start node, flat scope).
//
// In addition to the Class-A findings / Class-B bundle, RunWith carries the
// gathered Scope.Group through onto the result and projects the DETERMINISTIC
// suggested_next leads + unknowns over it (design-doc §6/§7 — Hylla-deterministic,
// never agent-derived).
func (e *Engine) RunWith(ctx context.Context, recipe Recipe, req ScopeRequest) (DebriefResult, error) {
	if err := recipe.Validate(); err != nil {
		return DebriefResult{}, fmt.Errorf("debrief: Engine.Run: %w", err)
	}

	req.Key = recipe.Scope
	scope, err := e.scope.Gather(ctx, req)
	if err != nil {
		return DebriefResult{}, fmt.Errorf("debrief: Engine.Run: recipe %q: gather scope %q: %w",
			recipe.Name, recipe.Scope, err)
	}

	group := scope.Group
	suggested := SuggestNext(group)

	switch recipe.Class {
	case RecipeClassDeterministic:
		findings, err := e.runChecks(ctx, recipe, scope)
		if err != nil {
			return DebriefResult{}, err
		}
		return DebriefResult{
			Recipe:    recipe.Name,
			Class:     recipe.Class,
			Findings:  findings,
			Group:     group,
			Suggested: suggested,
			Unknowns:  group.Unknowns,
		}, nil

	case RecipeClassSemantic:
		bundle := buildBundle(recipe, scope)
		return DebriefResult{
			Recipe:    recipe.Name,
			Class:     recipe.Class,
			Bundle:    bundle,
			Group:     group,
			Suggested: suggested,
			Unknowns:  group.Unknowns,
		}, nil

	default:
		// Unreachable after Validate, but fail loud rather than return a
		// zero-value result for an unhandled class.
		return DebriefResult{}, fmt.Errorf("debrief: Engine.Run: recipe %q: unhandled class %q",
			recipe.Name, recipe.Class)
	}
}

// runChecks runs each analyzer's five §6.12 check categories over the gathered
// scope and returns only the findings whose Rule matches one of the recipe's
// named check categories. The analyzers run in registration order; categories
// run in a fixed order (Lint, Vet, DeadCode, Leak, Security), mirroring the
// check.Pipeline determinism contract.
//
// Critically, this path preserves the ORIGINAL lang.Finding values (with their
// real Reasons evidence chains) rather than round-tripping through SARIF and
// back. The SARIF serialization in check.Pipeline is an output format — the
// in-process canonical representation is lang.Finding, and the evidence chain
// in Reasons must not be replaced by a synthetic stub.
//
// A finding's Rule is the producing check's category; recipes name categories,
// so the selector is an exact-set membership test on Rule.
func (e *Engine) runChecks(ctx context.Context, recipe Recipe, scope Scope) ([]lang.Finding, error) {
	selected := make(map[string]bool, len(recipe.Checks))
	for _, c := range recipe.Checks {
		// Defence in depth: Validate already rejected unknown categories, but a
		// recipe reaching here off the validated path must still fail loud.
		if !isKnownCheck(c) {
			return nil, fmt.Errorf("debrief: Engine.Run: recipe %q: unknown check category %q",
				recipe.Name, c)
		}
		selected[string(c)] = true
	}

	input := lang.AnalysisInput{Files: scope.Files}

	// Run analyzers directly to preserve the original lang.Finding values
	// (Reasons included). Using e.pipeline.Run would convert findings to SARIF
	// and back, replacing the real Reasons with a synthetic "§6.12 check X"
	// stub — a Class-A evidence-loss bug.
	type checkEntry struct {
		category string
		fn       func(context.Context, lang.AnalysisInput) ([]lang.Finding, error)
	}
	var findings []lang.Finding
	for _, a := range e.analyzers {
		if err := ctx.Err(); err != nil {
			return nil, fmt.Errorf("debrief: Engine.Run: recipe %q: cancelled before analyzer %q: %w",
				recipe.Name, a.Name(), err)
		}
		checks := []checkEntry{
			{string(CheckLint), a.Lint},
			{string(CheckVet), a.Vet},
			{string(CheckDeadCode), a.DeadCode},
			{string(CheckLeak), a.Leak},
			{string(CheckSecurity), a.Security},
		}
		for _, c := range checks {
			if !selected[c.category] {
				continue
			}
			got, err := c.fn(ctx, input)
			if err != nil {
				return nil, fmt.Errorf("debrief: Engine.Run: recipe %q: analyzer %q check %q: %w",
					recipe.Name, a.Name(), c.category, err)
			}
			for _, f := range got {
				if verr := f.Validate(); verr != nil {
					return nil, fmt.Errorf("debrief: Engine.Run: recipe %q: analyzer %q check %q produced an invalid finding: %w",
						recipe.Name, a.Name(), c.category, verr)
				}
				findings = append(findings, f)
			}
		}
	}
	return findings, nil
}

// buildBundle assembles the Class-B context bundle, enforcing the recipe's
// token budget (SPEC §6.13 anti-overload contract). It greedily includes
// context items in scope order while their summed ApproxTokens stays within the
// budget; items that would overflow are elided and reported — Hylla never
// silently truncates.
func buildBundle(recipe Recipe, scope Scope) ContextBundle {
	budget := recipe.Budget.MaxTokens
	used := 0
	kept := make([]ContextItem, 0, len(scope.ContextItems))
	elided := 0
	for _, item := range scope.ContextItems {
		cost := item.ApproxTokens
		if cost < 0 {
			cost = 0
		}
		if used+cost > budget {
			elided++
			continue
		}
		used += cost
		kept = append(kept, item)
	}
	return ContextBundle{
		Question: recipe.Question,
		Items:    kept,
		Elision: Elision{
			Elided:       elided,
			BudgetTokens: budget,
			UsedTokens:   used,
		},
	}
}
