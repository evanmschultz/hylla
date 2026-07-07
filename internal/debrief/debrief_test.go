package debrief

import (
	"context"
	"errors"
	"fmt"
	"testing"

	"github.com/evanmschultz/hylla/internal/lang"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/hylla-io/bage/pkg/bage"
)

// fakeScope is a preset ScopeQuery test double. It returns the configured
// (scope, err) pair unconditionally, regardless of the request key.
// To exercise the success path, set scope to a valid Scope and leave err nil.
// To exercise the unknown-scope path, set err to a pre-wrapped ErrUnknownScope
// value — the preset error is canned data, not synthesized from the request.
type fakeScope struct {
	scope Scope
	err   error
	// got records the last ScopeRequest received for assertion (observation only).
	got ScopeRequest
}

func (f *fakeScope) Gather(_ context.Context, req ScopeRequest) (Scope, error) {
	f.got = req
	return f.scope, f.err
}

// stubAnalyzer is a per-category Analyzer test double: each check method returns
// the findings the test wired for that category, letting tests drive exact
// Class-A finding sets without a concrete language adapter.
type stubAnalyzer struct {
	byCategory map[CheckCategory][]lang.Finding
}

func (s stubAnalyzer) Lang() bage.Lang { return bage.LangGo }
func (s stubAnalyzer) Name() string    { return "stub" }

func (s stubAnalyzer) emit(c CheckCategory) ([]lang.Finding, error) {
	return s.byCategory[c], nil
}

func (s stubAnalyzer) Lint(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return s.emit(CheckLint)
}

func (s stubAnalyzer) Vet(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return s.emit(CheckVet)
}

func (s stubAnalyzer) DeadCode(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return s.emit(CheckDeadCode)
}

func (s stubAnalyzer) Leak(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return s.emit(CheckLeak)
}

func (s stubAnalyzer) Security(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return s.emit(CheckSecurity)
}

var _ lang.Analyzer = stubAnalyzer{}

func leakFinding() lang.Finding {
	return lang.Finding{
		Rule:    string(CheckLeak),
		Message: "acquire without release at foo()",
		Reasons: []string{"alloc at L10", "no paired release on path"},
	}
}

func deadFinding() lang.Finding {
	return lang.Finding{
		Rule:    string(CheckDeadCode),
		Message: "unreachable function bar()",
		Reasons: []string{"no inbound call edges"},
	}
}

// groupScope is a preset ScopeQuery test double that returns a fixed Scope
// carrying a GraphGroup and context items, so the Engine's Group/Suggested/
// Unknowns wiring can be exercised without a live graph. It returns the
// configured (scope, err) pair unconditionally — no synthesis from the request.
type groupScope struct {
	scope Scope
	err   error
	// got records the last ScopeRequest received for observation only.
	got ScopeRequest
}

func (g *groupScope) Gather(_ context.Context, req ScopeRequest) (Scope, error) {
	g.got = req
	return g.scope, g.err
}

// TestEngineRunWith_CarriesGroupAndSuggestions verifies the Engine threads the
// gathered GraphGroup AND the DETERMINISTIC suggested_next projection onto the
// result for a Class-B neighborhood scope — the connected-group contract.
func TestEngineRunWith_CarriesGroupAndSuggestions(t *testing.T) {
	group := GraphGroup{
		Nodes: []GroupNode{
			{ID: "start", Kind: "code.Block", EnrichmentStatus: EnrichmentStatusEnriched},
			{ID: "stale", Kind: "code.Block", EnrichmentStatus: ""}, // unenriched -> lead
			{ID: "concept.x", Kind: "concept.Concept", EnrichmentStatus: EnrichmentStatusEnriched},
		},
		Edges: []GroupEdge{
			{Source: "start", Target: "concept.x", RelationKind: "analogous-to", ConfidenceTier: "INFERRED"},
		},
		Unknowns: []string{"dangling"},
	}
	scope := &groupScope{scope: Scope{Group: group, ContextItems: []ContextItem{{NodeID: "start", Evidence: "e", ApproxTokens: 1}}}}
	eng, err := NewEngine(scope)
	if err != nil {
		t.Fatalf("NewEngine: %v", err)
	}
	r := Recipe{Name: "debrief", Class: RecipeClassSemantic, Scope: "neighborhood", Question: "what connects?", Budget: TokenBudget{MaxTokens: 100}}
	res, err := eng.RunWith(context.Background(), r, ScopeRequest{Key: "ignored", StartNodeID: "start"})
	if err != nil {
		t.Fatalf("RunWith: %v", err)
	}
	if len(res.Group.Nodes) != 3 {
		t.Fatalf("Group.Nodes = %d, want 3", len(res.Group.Nodes))
	}
	if len(res.Unknowns) != 1 || res.Unknowns[0] != "dangling" {
		t.Fatalf("Unknowns = %v, want [dangling]", res.Unknowns)
	}
	// Deterministic suggestions: stale (unenriched), concept.x (cross-artifact +
	// unconfirmed-edge far end), start (unconfirmed-edge source).
	wantReasons := map[string]map[SuggestReason]bool{
		"stale":     {SuggestReasonUnenriched: true},
		"concept.x": {SuggestReasonCrossArtifactConcept: true, SuggestReasonUnconfirmedEdge: true},
		"start":     {SuggestReasonUnconfirmedEdge: true},
	}
	for _, s := range res.Suggested {
		if verr := s.Validate(); verr != nil {
			t.Fatalf("Suggested %+v invalid: %v", s, verr)
		}
		if !wantReasons[s.NodeID][s.Reason] {
			t.Fatalf("unexpected suggestion %+v", s)
		}
	}
	if len(res.Suggested) != 4 {
		t.Fatalf("Suggested count = %d (%+v), want 4", len(res.Suggested), res.Suggested)
	}
}

// TestSuggestion_Validate covers the closed-enumeration + non-empty-id contract.
func TestSuggestion_Validate(t *testing.T) {
	tests := []struct {
		name    string
		s       Suggestion
		wantErr bool
	}{
		{"valid", Suggestion{NodeID: "n", Reason: SuggestReasonHighFanIn}, false},
		{"empty id", Suggestion{NodeID: "", Reason: SuggestReasonHighFanIn}, true},
		{"bad reason", Suggestion{NodeID: "n", Reason: "made-up"}, true},
		{"empty reason", Suggestion{NodeID: "n", Reason: ""}, true},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			err := tt.s.Validate()
			if tt.wantErr != (err != nil) {
				t.Fatalf("Validate(%+v) err = %v, wantErr %v", tt.s, err, tt.wantErr)
			}
		})
	}
}

// TestSuggestNext_DeterministicAndHighFanIn verifies the projection is stable
// regardless of input slice order and that the high-fan-in heuristic fires at
// the threshold.
func TestSuggestNext_DeterministicAndHighFanIn(t *testing.T) {
	hub := GroupNode{ID: "hub", Kind: "code.Block", EnrichmentStatus: EnrichmentStatusEnriched}
	a := GroupNode{ID: "a", Kind: "code.Block", EnrichmentStatus: EnrichmentStatusEnriched}
	b := GroupNode{ID: "b", Kind: "code.Block", EnrichmentStatus: EnrichmentStatusEnriched}
	edges := []GroupEdge{
		{Source: "a", Target: "hub", RelationKind: "calls", ConfidenceTier: "EXTRACTED"},
		{Source: "b", Target: "hub", RelationKind: "calls", ConfidenceTier: "EXTRACTED"},
	}
	g1 := GraphGroup{Nodes: []GroupNode{hub, a, b}, Edges: edges}
	g2 := GraphGroup{Nodes: []GroupNode{b, hub, a}, Edges: []GroupEdge{edges[1], edges[0]}}
	s1 := SuggestNext(g1)
	s2 := SuggestNext(g2)
	if len(s1) != 1 || s1[0].NodeID != "hub" || s1[0].Reason != SuggestReasonHighFanIn {
		t.Fatalf("SuggestNext = %+v, want single hub high_fan_in", s1)
	}
	if len(s2) != len(s1) || s2[0] != s1[0] {
		t.Fatalf("SuggestNext not order-independent: %+v vs %+v", s1, s2)
	}
	if SuggestNext(GraphGroup{}) != nil {
		t.Fatal("SuggestNext(empty) should be nil")
	}
}

// TestSortGraphGroup_StableOrder verifies the deterministic ordering helper.
func TestSortGraphGroup_StableOrder(t *testing.T) {
	g := GraphGroup{
		Nodes: []GroupNode{{ID: "z"}, {ID: "a"}, {ID: "m"}},
		Edges: []GroupEdge{
			{Source: "b", Target: "a", RelationKind: "x"},
			{Source: "a", Target: "z", RelationKind: "y"},
			{Source: "a", Target: "z", RelationKind: "x"},
		},
		Unknowns: []string{"q", "b"},
	}
	SortGraphGroup(&g)
	if g.Nodes[0].ID != "a" || g.Nodes[2].ID != "z" {
		t.Fatalf("Nodes not id-sorted: %+v", g.Nodes)
	}
	if g.Edges[0].Source != "a" || g.Edges[0].RelationKind != "x" {
		t.Fatalf("Edges not sorted by (src,tgt,rel): %+v", g.Edges)
	}
	if g.Unknowns[0] != "b" {
		t.Fatalf("Unknowns not sorted: %v", g.Unknowns)
	}
}

func TestRecipeValidate(t *testing.T) {
	base := Recipe{
		Name:   "leaks",
		Class:  RecipeClassDeterministic,
		Scope:  "pkg",
		Checks: []CheckCategory{CheckLeak},
		Budget: TokenBudget{MaxTokens: 1000},
	}
	tests := []struct {
		name    string
		mutate  func(r *Recipe)
		wantErr bool
	}{
		{"valid class A", func(r *Recipe) {}, false},
		{"empty name", func(r *Recipe) { r.Name = "" }, true},
		{"empty scope", func(r *Recipe) { r.Scope = "" }, true},
		{"invalid class", func(r *Recipe) { r.Class = "Z" }, true},
		{"zero budget", func(r *Recipe) { r.Budget.MaxTokens = 0 }, true},
		{"negative budget", func(r *Recipe) { r.Budget.MaxTokens = -5 }, true},
		{"unknown check", func(r *Recipe) { r.Checks = []CheckCategory{"bogus"} }, true},
		{"class A no checks", func(r *Recipe) { r.Checks = nil }, true},
		{"class A with question", func(r *Recipe) { r.Question = "really?" }, true},
		{"valid class B", func(r *Recipe) {
			r.Class = RecipeClassSemantic
			r.Checks = nil
			r.Question = "is it real?"
		}, false},
		{"class B no question", func(r *Recipe) {
			r.Class = RecipeClassSemantic
			r.Checks = nil
			r.Question = ""
		}, true},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			r := base
			tt.mutate(&r)
			err := r.Validate()
			if tt.wantErr && err == nil {
				t.Fatalf("Validate: expected error, got nil")
			}
			if !tt.wantErr && err != nil {
				t.Fatalf("Validate: unexpected error: %v", err)
			}
		})
	}
}

func TestNewRecipeSet_DuplicateAndUnknown(t *testing.T) {
	r := Recipe{Name: "a", Class: RecipeClassDeterministic, Scope: "s", Checks: []CheckCategory{CheckLeak}, Budget: TokenBudget{MaxTokens: 10}}
	if _, err := NewRecipeSet(r, r); err == nil {
		t.Fatalf("NewRecipeSet: expected duplicate-name error, got nil")
	}
	set, err := NewRecipeSet(r)
	if err != nil {
		t.Fatalf("NewRecipeSet: unexpected error: %v", err)
	}
	if _, err := set.Get("missing"); !errors.Is(err, ErrUnknownRecipe) {
		t.Fatalf("Get: expected ErrUnknownRecipe, got %v", err)
	}
	got, err := set.Get("a")
	if err != nil || got.Name != "a" {
		t.Fatalf("Get: expected recipe a, got %+v err=%v", got, err)
	}
	if names := set.Names(); len(names) != 1 || names[0] != "a" {
		t.Fatalf("Names: expected [a], got %v", names)
	}
}

func TestEngineRun_ClassA(t *testing.T) {
	files := []ports.ParsedFile{{Path: "/repo/foo.go", URI: "file:///repo/foo.go"}}
	scope := &fakeScope{scope: Scope{Files: files}}
	analyzer := stubAnalyzer{byCategory: map[CheckCategory][]lang.Finding{
		CheckLeak:     {leakFinding()},
		CheckDeadCode: {deadFinding()},
	}}
	eng, err := NewEngine(scope, analyzer)
	if err != nil {
		t.Fatalf("NewEngine: %v", err)
	}

	tests := []struct {
		name      string
		checks    []CheckCategory
		wantRules []string
	}{
		{"leak only selects leak", []CheckCategory{CheckLeak}, []string{string(CheckLeak)}},
		{"deadcode only selects deadcode", []CheckCategory{CheckDeadCode}, []string{string(CheckDeadCode)}},
		{"both selected", []CheckCategory{CheckLeak, CheckDeadCode}, []string{string(CheckLeak), string(CheckDeadCode)}},
		{"unselected category excluded", []CheckCategory{CheckSecurity}, nil},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			r := Recipe{Name: "r", Class: RecipeClassDeterministic, Scope: "pkg", Checks: tt.checks, Budget: TokenBudget{MaxTokens: 100}}
			res, err := eng.Run(context.Background(), r)
			if err != nil {
				t.Fatalf("Run: %v", err)
			}
			if res.Class != RecipeClassDeterministic {
				t.Fatalf("Run: expected class A, got %q", res.Class)
			}
			if res.Bundle.Question != "" || len(res.Bundle.Items) != 0 {
				t.Fatalf("Run: class A must carry no bundle, got %+v", res.Bundle)
			}
			gotRules := make([]string, 0, len(res.Findings))
			for _, f := range res.Findings {
				gotRules = append(gotRules, f.Rule)
				if verr := f.Validate(); verr != nil {
					t.Fatalf("Run: produced finding fails §6.12 contract: %v", verr)
				}
			}
			if len(gotRules) != len(tt.wantRules) {
				t.Fatalf("Run: rules = %v, want %v", gotRules, tt.wantRules)
			}
			want := map[string]bool{}
			for _, w := range tt.wantRules {
				want[w] = true
			}
			for _, g := range gotRules {
				if !want[g] {
					t.Fatalf("Run: unexpected rule %q in %v (want %v)", g, gotRules, tt.wantRules)
				}
			}
		})
	}
}

func TestEngineRun_ClassB_BundleNoJudgment(t *testing.T) {
	items := []ContextItem{
		{NodeID: "n1", Evidence: "alloc site", ApproxTokens: 30},
		{NodeID: "n2", Evidence: "call path", ApproxTokens: 30},
		{NodeID: "n3", Evidence: "related finding", ApproxTokens: 30},
	}
	scope := &fakeScope{scope: Scope{ContextItems: items}}
	eng, err := NewEngine(scope) // no analyzers needed for class B
	if err != nil {
		t.Fatalf("NewEngine: %v", err)
	}
	r := Recipe{
		Name:     "exploit-triage",
		Class:    RecipeClassSemantic,
		Scope:    "suspect",
		Question: "is this a real exploit or a false positive?",
		Budget:   TokenBudget{MaxTokens: 1000},
	}
	res, err := eng.Run(context.Background(), r)
	if err != nil {
		t.Fatalf("Run: %v", err)
	}
	if res.Class != RecipeClassSemantic {
		t.Fatalf("Run: expected class B, got %q", res.Class)
	}
	if len(res.Findings) != 0 {
		t.Fatalf("Run: class B must carry no findings (no embedded judgment), got %d", len(res.Findings))
	}
	if res.Bundle.Question != r.Question {
		t.Fatalf("Run: bundle question = %q, want %q", res.Bundle.Question, r.Question)
	}
	if len(res.Bundle.Items) != 3 {
		t.Fatalf("Run: expected 3 context items, got %d", len(res.Bundle.Items))
	}
	if res.Bundle.Elision.Elided != 0 {
		t.Fatalf("Run: expected no elision under generous budget, got %d", res.Bundle.Elision.Elided)
	}
	if res.Bundle.Elision.UsedTokens != 90 {
		t.Fatalf("Run: expected 90 used tokens, got %d", res.Bundle.Elision.UsedTokens)
	}
}

func TestEngineRun_ClassB_BudgetElisionReported(t *testing.T) {
	items := []ContextItem{
		{NodeID: "n1", Evidence: "a", ApproxTokens: 40},
		{NodeID: "n2", Evidence: "b", ApproxTokens: 40},
		{NodeID: "n3", Evidence: "c", ApproxTokens: 40},
	}
	scope := &fakeScope{scope: Scope{ContextItems: items}}
	eng, _ := NewEngine(scope)
	r := Recipe{
		Name:     "triage",
		Class:    RecipeClassSemantic,
		Scope:    "big",
		Question: "verdict?",
		Budget:   TokenBudget{MaxTokens: 50}, // fits only the first item
	}
	res, err := eng.Run(context.Background(), r)
	if err != nil {
		t.Fatalf("Run: %v", err)
	}
	if len(res.Bundle.Items) != 1 {
		t.Fatalf("Run: expected 1 item to fit budget 50, got %d", len(res.Bundle.Items))
	}
	if res.Bundle.Elision.Elided != 2 {
		t.Fatalf("Run: expected 2 elided, got %d", res.Bundle.Elision.Elided)
	}
	if res.Bundle.Elision.BudgetTokens != 50 || res.Bundle.Elision.UsedTokens != 40 {
		t.Fatalf("Run: elision report = %+v, want budget=50 used=40", res.Bundle.Elision)
	}
}

func TestEngineRun_UnknownScope_FailsLoud(t *testing.T) {
	// Preset error is canned data — not synthesized from the request key.
	presetErr := fmt.Errorf("fake scope: %q: %w", "nope", ErrUnknownScope)
	scope := &fakeScope{err: presetErr}
	eng, _ := NewEngine(scope)
	r := Recipe{Name: "r", Class: RecipeClassDeterministic, Scope: "nope", Checks: []CheckCategory{CheckLeak}, Budget: TokenBudget{MaxTokens: 10}}
	_, err := eng.Run(context.Background(), r)
	if err == nil {
		t.Fatalf("Run: expected unknown-scope error, got nil")
	}
	// Regression: fakeScope.Gather must wrap ErrUnknownScope so callers can
	// inspect with errors.Is — the ScopeQuery contract mandates wrapping.
	if !errors.Is(err, ErrUnknownScope) {
		t.Fatalf("Run: expected errors.Is(err, ErrUnknownScope) to be true; got %v", err)
	}
}

func TestEngineRun_InvalidRecipe_FailsLoud(t *testing.T) {
	scope := &fakeScope{scope: Scope{}}
	eng, _ := NewEngine(scope)
	// Class A with no checks is invalid; Run must re-validate and reject.
	r := Recipe{Name: "r", Class: RecipeClassDeterministic, Scope: "pkg", Budget: TokenBudget{MaxTokens: 10}}
	if _, err := eng.Run(context.Background(), r); err == nil {
		t.Fatalf("Run: expected validation error, got nil")
	}
}

func TestNewEngine_NilDeps_FailLoud(t *testing.T) {
	if _, err := NewEngine(nil); err == nil {
		t.Fatalf("NewEngine: expected nil-scope error, got nil")
	}
	if _, err := NewEngine(&fakeScope{}, nil); err == nil {
		t.Fatalf("NewEngine: expected nil-analyzer error, got nil")
	}
}

// TestEngineRun_ClassA_PreservesOriginalReasons is a regression test for the
// evidence-loss bug: sarifResultToFinding previously replaced the original
// lang.Finding.Reasons with a synthetic "§6.12 check X" stub. The fix
// preserves the original lang.Finding values by running analyzers directly
// instead of round-tripping through SARIF.
func TestEngineRun_ClassA_PreservesOriginalReasons(t *testing.T) {
	files := []ports.ParsedFile{{Path: "/repo/foo.go", URI: "file:///repo/foo.go"}}
	scope := &fakeScope{scope: Scope{Files: files}}

	// leakFinding carries two real evidence reasons — these must survive the
	// Engine.Run path unchanged.
	wantReasons := leakFinding().Reasons
	analyzer := stubAnalyzer{byCategory: map[CheckCategory][]lang.Finding{
		CheckLeak: {leakFinding()},
	}}
	eng, err := NewEngine(scope, analyzer)
	if err != nil {
		t.Fatalf("NewEngine: %v", err)
	}

	r := Recipe{
		Name:   "leak-check",
		Class:  RecipeClassDeterministic,
		Scope:  "pkg",
		Checks: []CheckCategory{CheckLeak},
		Budget: TokenBudget{MaxTokens: 100},
	}
	res, err := eng.Run(context.Background(), r)
	if err != nil {
		t.Fatalf("Run: %v", err)
	}
	if len(res.Findings) != 1 {
		t.Fatalf("Run: expected 1 finding, got %d", len(res.Findings))
	}
	got := res.Findings[0]
	if len(got.Reasons) != len(wantReasons) {
		t.Fatalf("Run: finding Reasons len = %d, want %d; got %v", len(got.Reasons), len(wantReasons), got.Reasons)
	}
	for i, r := range wantReasons {
		if got.Reasons[i] != r {
			t.Fatalf("Run: finding Reasons[%d] = %q, want %q", i, got.Reasons[i], r)
		}
	}
	// Must not be the synthetic stub the old code emitted.
	for _, reason := range got.Reasons {
		if reason == fmt.Sprintf("§6.12 check %q", string(CheckLeak)) {
			t.Fatalf("Run: found synthetic stub reason %q — original evidence chain was not preserved", reason)
		}
	}
}

// TestBuildBundle_NegativeApproxTokens verifies that a ContextItem with a
// negative ApproxTokens value is treated as zero cost (clamped to 0) so the
// Engine does not erroneously bloat the used-token count or reject an item
// that should fit within the budget.
func TestBuildBundle_NegativeApproxTokens(t *testing.T) {
	items := []ContextItem{
		{NodeID: "n1", Evidence: "positive", ApproxTokens: 10},
		{NodeID: "n2", Evidence: "negative", ApproxTokens: -50}, // clamped to 0
		{NodeID: "n3", Evidence: "zero", ApproxTokens: 0},
	}
	r := Recipe{
		Name:     "b",
		Class:    RecipeClassSemantic,
		Scope:    "s",
		Question: "q?",
		Budget:   TokenBudget{MaxTokens: 20}, // only 10 tokens of real cost — all three must fit
	}
	scope := Scope{ContextItems: items}
	bundle := buildBundle(r, scope)

	if len(bundle.Items) != 3 {
		t.Fatalf("buildBundle: expected all 3 items to fit (negative cost clamped to 0), got %d; elision=%+v",
			len(bundle.Items), bundle.Elision)
	}
	// n2's negative cost is clamped to 0; only n1's 10 tokens are counted.
	if bundle.Elision.UsedTokens != 10 {
		t.Fatalf("buildBundle: expected UsedTokens=10 (negative clamped to 0), got %d", bundle.Elision.UsedTokens)
	}
	if bundle.Elision.Elided != 0 {
		t.Fatalf("buildBundle: expected no elision, got %d", bundle.Elision.Elided)
	}
}
