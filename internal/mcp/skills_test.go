package mcp

import (
	"context"
	"errors"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/skill"
)

// classBRecipe is a Class-B (semantic) recipe: it gathers context and asks a
// question, and the tool returns the bundle WITHOUT any embedded judgment.
func classBRecipe() skill.Recipe {
	return skill.Recipe{
		Name:     "explain",
		Class:    skill.RecipeClassSemantic,
		Scope:    "artifact",
		Question: "is this a real issue?",
		Budget:   skill.TokenBudget{MaxTokens: 1000},
	}
}

// classARecipe is a Class-A (deterministic) recipe naming a §6.12 check.
func classARecipe() skill.Recipe {
	return skill.Recipe{
		Name:   "deadcode",
		Class:  skill.RecipeClassDeterministic,
		Scope:  "artifact",
		Checks: []skill.CheckCategory{skill.CheckDeadCode},
		Budget: skill.TokenBudget{MaxTokens: 1000},
	}
}

func mustRecipeSet(t *testing.T, recipes ...skill.Recipe) *skill.RecipeSet {
	t.Helper()
	rs, err := skill.NewRecipeSet(recipes...)
	if err != nil {
		t.Fatalf("NewRecipeSet = %v", err)
	}
	return rs
}

// nodeWithSummary builds a node whose summary becomes the Class-B context
// evidence for that node.
func nodeWithSummary(id, summary string) ports.Node {
	n := validCodeNode(id)
	n.Core.Summary = summary
	return n
}

func TestHandleSkillRun_ClassB_ReturnsContextBundleNoJudgment(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{
		nodeWithSummary("n1", "first summary"),
		nodeWithSummary("n2", "second summary"),
	}}
	srv, err := NewServer(store, WithSkills(mustRecipeSet(t, classBRecipe())))
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}

	in := skillRunInput{scope: scope{ArtifactID: "a", Branch: "main"}, Recipe: "explain"}
	_, out, err := srv.handleSkillRun(context.Background(), nil, in)
	if err != nil {
		t.Fatalf("handleSkillRun = %v, want nil", err)
	}
	if out.Class != "B" {
		t.Fatalf("Class = %q, want B", out.Class)
	}
	if out.Question != "is this a real issue?" {
		t.Fatalf("Question = %q, want the recipe question", out.Question)
	}
	if len(out.Findings) != 0 {
		t.Fatalf("Class-B output must carry no Findings, got %d", len(out.Findings))
	}
	if len(out.Items) != 2 {
		t.Fatalf("Items = %d, want 2 (one per node)", len(out.Items))
	}
	gotEvidence := map[string]string{}
	for _, it := range out.Items {
		gotEvidence[it.NodeID] = it.Evidence
	}
	if gotEvidence["n1"] != "first summary" || gotEvidence["n2"] != "second summary" {
		t.Fatalf("context evidence not sourced from node summaries: %v", gotEvidence)
	}
}

// TestHandleSkillRun_ClassA_FailsLoud is the regression test for the
// silent-fail bug: storageScopeQuery cannot populate Scope.Files (it holds
// graph-node summaries, not parsed source), so running a Class-A recipe over
// the MCP surface would silently produce zero findings. The fix must fail loud
// with ErrClassAUnsupported instead of returning an empty (misleading) result.
func TestHandleSkillRun_ClassA_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{validCodeNode("n1")}}
	srv, err := NewServer(store, WithSkills(mustRecipeSet(t, classARecipe())))
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}

	in := skillRunInput{scope: scope{ArtifactID: "a", Branch: "main"}, Recipe: "deadcode"}
	_, _, err = srv.handleSkillRun(context.Background(), nil, in)
	if err == nil {
		t.Fatal("want ErrClassAUnsupported for Class-A recipe over MCP surface, got nil (silent-fail regression)")
	}
	if !errors.Is(err, ErrClassAUnsupported) {
		t.Fatalf("error = %v, want wrapped ErrClassAUnsupported", err)
	}
}

func TestHandleSkillRun_UnknownRecipe_FailsLoud(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&enrichStorage{}, WithSkills(mustRecipeSet(t, classBRecipe())))
	in := skillRunInput{scope: scope{ArtifactID: "a", Branch: "main"}, Recipe: "nope"}
	_, _, err := srv.handleSkillRun(context.Background(), nil, in)
	if err == nil {
		t.Fatal("want fail-loud error for unknown recipe, got nil")
	}
	if !errors.Is(err, skill.ErrUnknownRecipe) {
		t.Fatalf("error = %v, want wrapped ErrUnknownRecipe", err)
	}
}

func TestHandleSkillRun_Validation(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&enrichStorage{}, WithSkills(mustRecipeSet(t, classBRecipe())))
	tests := []struct {
		name string
		in   skillRunInput
	}{
		{"missing artifact_id", skillRunInput{scope: scope{Branch: "main"}, Recipe: "explain"}},
		{"missing branch", skillRunInput{scope: scope{ArtifactID: "a"}, Recipe: "explain"}},
		{"missing recipe", skillRunInput{scope: scope{ArtifactID: "a", Branch: "main"}}},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if _, _, err := srv.handleSkillRun(context.Background(), nil, tc.in); err == nil {
				t.Fatal("want validation error, got nil")
			}
		})
	}
}

func TestHandleSkillRun_ScopeQueryError_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryErr: errors.New("query boom")}
	srv, _ := NewServer(store, WithSkills(mustRecipeSet(t, classBRecipe())))
	in := skillRunInput{scope: scope{ArtifactID: "a", Branch: "main"}, Recipe: "explain"}
	if _, _, err := srv.handleSkillRun(context.Background(), nil, in); err == nil {
		t.Fatal("want error when the scope query fails, got nil")
	}
}

// TestStorageScopeQuery_UnknownKey_ReturnsErrUnknownScope is the regression
// test for the contract violation: Gather previously ignored its scopeKey
// parameter entirely, meaning a recipe carrying any key (even a typo'd or
// future scope) would silently gather the same artifact-nodes scope. The fix
// must return a wrapped skill.ErrUnknownScope for any key that is not
// "artifact".
func TestStorageScopeQuery_UnknownKey_ReturnsErrUnknownScope(t *testing.T) {
	t.Parallel()
	q := &storageScopeQuery{
		storage: &enrichStorage{queryNodes: []ports.Node{validCodeNode("n1")}},
		ref:     core.ArtifactRef{ArtifactID: "a", Branch: "main"},
	}
	_, err := q.Gather(context.Background(), "bogus-scope-key")
	if err == nil {
		t.Fatal("want ErrUnknownScope for unrecognised scope key, got nil (contract violation regression)")
	}
	if !errors.Is(err, skill.ErrUnknownScope) {
		t.Fatalf("error = %v, want wrapped skill.ErrUnknownScope", err)
	}
}

// TestStorageScopeQuery_ArtifactKey_Succeeds asserts that the recognised
// "artifact" scope key does not return ErrUnknownScope (the positive case
// for the scopeKey validation guard).
func TestStorageScopeQuery_ArtifactKey_Succeeds(t *testing.T) {
	t.Parallel()
	q := &storageScopeQuery{
		storage: &enrichStorage{queryNodes: []ports.Node{validCodeNode("n1")}},
		ref:     core.ArtifactRef{ArtifactID: "a", Branch: "main"},
	}
	got, err := q.Gather(context.Background(), "artifact")
	if err != nil {
		t.Fatalf("Gather(artifact) = %v, want nil", err)
	}
	if len(got.ContextItems) != 1 {
		t.Fatalf("ContextItems = %d, want 1", len(got.ContextItems))
	}
}

func TestHandleSkillList_ReturnsSortedNames(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&enrichStorage{}, WithSkills(mustRecipeSet(t, classBRecipe(), classARecipe())))
	in := skillListInput{scope: scope{ArtifactID: "a", Branch: "main"}}
	_, out, err := srv.handleSkillList(context.Background(), nil, in)
	if err != nil {
		t.Fatalf("handleSkillList = %v, want nil", err)
	}
	// Names are sorted: "deadcode" < "explain".
	if len(out.Recipes) != 2 || out.Recipes[0] != "deadcode" || out.Recipes[1] != "explain" {
		t.Fatalf("Recipes = %v, want [deadcode explain]", out.Recipes)
	}
}

func TestHandleSkillList_Validation_Unscoped(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&enrichStorage{}, WithSkills(mustRecipeSet(t, classBRecipe())))
	in := skillListInput{scope: scope{Branch: "main"}}
	if _, _, err := srv.handleSkillList(context.Background(), nil, in); err == nil {
		t.Fatal("want validation error for unscoped list, got nil")
	}
}

func TestWithSkills_RegistersSkillTools(t *testing.T) {
	t.Parallel()
	// Without skills, the server records no recipe set and build omits the tools.
	noSkill, _ := NewServer(&enrichStorage{})
	if noSkill.recipes != nil {
		t.Fatal("server without WithSkills unexpectedly has a recipe set")
	}
	if noSkill.build() == nil {
		t.Fatal("build without skills returned nil")
	}

	// With skills, the server records the set and build registers the tools.
	withSkill, _ := NewServer(&enrichStorage{}, WithSkills(mustRecipeSet(t, classBRecipe())))
	if withSkill.recipes == nil {
		t.Fatal("WithSkills did not wire a recipe set")
	}
	if withSkill.build() == nil {
		t.Fatal("build with skills returned nil")
	}
}

func TestApproxTokens(t *testing.T) {
	t.Parallel()
	if got := approxTokens(""); got != 0 {
		t.Fatalf("approxTokens(empty) = %d, want 0", got)
	}
	if got := approxTokens("ab"); got != 1 {
		t.Fatalf("approxTokens(short) = %d, want 1 (floor)", got)
	}
	if got := approxTokens("12345678"); got != 2 {
		t.Fatalf("approxTokens(8 chars) = %d, want 2", got)
	}
}
