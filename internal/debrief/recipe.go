// Package debrief implements the SPEC §6.13 deterministic debrief / recipe layer:
// a declarative recipe that composes scoped graph reads (§1.1.16) and the §6.12
// check pipeline into a single named, token-budgeted finding surface for a
// consumer's agent.
//
// A recipe is CONFIG, not code (SPEC §6.13): it names the scope to gather, the
// §6.12 checks to run, its finding class, and a context budget. The Engine
// (engine.go) RUNS a recipe deterministically — gather scope via an injected
// query seam, run the named checks via internal/check, and produce a
// DebriefResult. There is no LLM and no embedded agent harness: Hylla provides
// the deterministic primitive and the consumer's harness renders any semantic
// judgment (SPEC §1.1.20).
//
//   - Class A (RecipeClassDeterministic): the recipe's checks fully decide the
//     finding; the DebriefResult carries the findings directly — no model.
//   - Class B (RecipeClassSemantic): the recipe deterministically gathers the
//     minimal sufficient context (the suspect scope + the question) and returns
//     it; Hylla NEVER embeds the verdict (SPEC §1.1.20 / §6.13).
//
// This package builds the engine ONLY. MCP exposure of debriefs (`hylla_debrief_*`)
// is wired in internal/mcp (SPEC §6.13 "Consumer integration").
package debrief

import (
	"fmt"
	"sort"
)

// RecipeClass is the §6.13 finding-class discriminant of a recipe. It decides
// the shape of the DebriefResult the Engine produces.
type RecipeClass string

const (
	// RecipeClassDeterministic is Class A (SPEC §6.13): the recipe is fully
	// expressible as scoped reads + §6.12 checks, so the Engine returns the
	// findings directly with no model in the loop (dead-code, leak-pairing,
	// CVE, complexity).
	RecipeClassDeterministic RecipeClass = "A"

	// RecipeClassSemantic is Class B (SPEC §6.13): the question needs model
	// reasoning ("is this a real exploit", "does this violate the intended
	// invariant"). The Engine deterministically gathers the minimal context
	// bundle + the question and returns it; the consumer's agent renders the
	// verdict. Hylla NEVER embeds that judgment (SPEC §1.1.20).
	RecipeClassSemantic RecipeClass = "B"
)

// IsValid reports whether the class is one of the two defined constants.
func (c RecipeClass) IsValid() bool {
	switch c {
	case RecipeClassDeterministic, RecipeClassSemantic:
		return true
	default:
		return false
	}
}

// CheckCategory names one of the five §6.12 check categories that a recipe may
// compose. The values mirror the categories the check.Pipeline runs per
// Analyzer (lint, vet, dead-code, leak, security). The Engine maps each named
// category to the corresponding Analyzer method when running the recipe.
type CheckCategory string

// The five §6.12 check categories, matching the lang.Analyzer method set the
// check.Pipeline drives (see internal/check.Pipeline.Run).
const (
	CheckLint     CheckCategory = "lint"
	CheckVet      CheckCategory = "vet"
	CheckDeadCode CheckCategory = "dead-code"
	CheckLeak     CheckCategory = "leak"
	CheckSecurity CheckCategory = "security"
)

// isKnownCheck reports whether c is one of the five §6.12 categories. Used by
// Recipe.Validate to fail loud (SPEC §1.1.5) on an unknown check name in a
// recipe — a typo'd category in `.hylla/debriefs/` config is a configuration
// error, not a silent skip.
func isKnownCheck(c CheckCategory) bool {
	switch c {
	case CheckLint, CheckVet, CheckDeadCode, CheckLeak, CheckSecurity:
		return true
	default:
		return false
	}
}

// TokenBudget is the §6.13 context-budget contract (the load-bearing
// anti-overload mechanism). A recipe returns a minimal sufficient bundle, never
// a dump: MaxTokens caps the context the Engine returns; when gathered context
// exceeds it, the Engine elides the overflow and REPORTS what was elided in the
// DebriefResult (SPEC §6.13 "reports what was elided") rather than truncating
// silently.
type TokenBudget struct {
	// MaxTokens is the upper bound on context tokens the recipe may return.
	// Zero means "unbudgeted" is NOT permitted for a valid recipe — every
	// recipe MUST carry a positive budget (SPEC §6.13 falsifiable: an
	// un-token-budgeted debrief is an anti-overload violation). Validate rejects
	// a non-positive budget.
	MaxTokens int
}

// Trigger is an optional §6.13 auto-fire trigger declaring when a consumer
// harness should fire the recipe (e.g. on ingest of changed files, on PR).
// Hylla records the declared trigger; it does NOT itself run an agent loop that
// acts on it (SPEC §1.1.20) — the trigger is metadata the consumer's harness
// reads.
type Trigger string

// Recipe is a declarative §6.13 debrief recipe: a named composition of a scope
// query, a set of §6.12 checks, a finding class, and a context budget. It is
// authored as `.hylla/debriefs/` config (TOML/markdown), parsed into this struct,
// and run by the Engine.
//
// The struct is the in-process canonical form; the config parser (a later
// slice) maps file config onto it. This slice builds the type + its validation
// + the Engine that runs it.
type Recipe struct {
	// Name is the stable, unique recipe identifier (the `hylla_debrief_run` recipe
	// name at MCP-exposure time). Must be non-empty.
	Name string

	// Class is the §6.13 finding class (A deterministic / B semantic). Must be
	// one of the two RecipeClass constants.
	Class RecipeClass

	// Scope names the query the Engine runs to gather the recipe's working set
	// (the scoped subgraph / files in scope, §1.1.16). It is a key the injected
	// ScopeQuery resolves — the recipe never embeds a DGraph query; the Engine
	// takes a query seam as a dependency so it stays testable. Must be
	// non-empty.
	Scope string

	// Checks is the ordered set of §6.12 check categories this recipe runs over
	// the gathered scope. For a Class-A recipe it MUST be non-empty (the checks
	// ARE the finding). For a Class-B recipe it MAY be empty (the recipe only
	// gathers context for the consumer's agent) but, when present, every entry
	// must be a known category. Unknown categories fail Validate loud.
	Checks []CheckCategory

	// Question is the §6.13 Class-B prompt the consumer's agent answers over the
	// gathered context ("is this a real exploit vs a false positive"). REQUIRED
	// for Class B, FORBIDDEN for Class A — a Class-A recipe renders no question
	// because it embeds no judgment.
	Question string

	// Budget is the §6.13 context-budget contract. Must carry a positive
	// MaxTokens (an unbudgeted skill is a §6.13 anti-overload violation).
	Budget TokenBudget

	// Triggers are the optional §6.13 auto-fire triggers. Metadata only — Hylla
	// records them; the consumer's harness acts on them (§1.1.20).
	Triggers []Trigger
}

// Validate checks the recipe against the §6.13 well-formedness contract and
// fails loud (SPEC §1.1.5) on any violation — a malformed recipe in
// `.hylla/debriefs/` is a configuration error surfaced at load time, never a
// silent degradation.
//
// Rules:
//   - Name and Scope must be non-empty.
//   - Class must be one of the two RecipeClass constants.
//   - Budget.MaxTokens must be positive (no unbudgeted debrief, §6.13 falsifiable).
//   - Every entry in Checks must be a known §6.12 category.
//   - Class A: Checks must be non-empty AND Question must be empty (Class A
//     embeds no judgment, §1.1.20).
//   - Class B: Question must be non-empty (the context bundle is meaningless
//     without the question the consumer's agent answers).
func (r Recipe) Validate() error {
	if r.Name == "" {
		return fmt.Errorf("debrief: Recipe.Validate: Name must be non-empty")
	}
	if r.Scope == "" {
		return fmt.Errorf("debrief: Recipe.Validate: recipe %q: Scope must be non-empty", r.Name)
	}
	if !r.Class.IsValid() {
		return fmt.Errorf("debrief: Recipe.Validate: recipe %q: Class %q is not valid (expected %q or %q)",
			r.Name, r.Class, RecipeClassDeterministic, RecipeClassSemantic)
	}
	if r.Budget.MaxTokens <= 0 {
		return fmt.Errorf(
			"debrief: Recipe.Validate: recipe %q: Budget.MaxTokens must be positive (an un-token-budgeted debrief violates §6.13), got %d",
			r.Name, r.Budget.MaxTokens)
	}
	for _, c := range r.Checks {
		if !isKnownCheck(c) {
			return fmt.Errorf("debrief: Recipe.Validate: recipe %q: unknown check category %q (§6.12 categories: %s)",
				r.Name, c, knownChecksList())
		}
	}
	switch r.Class {
	case RecipeClassDeterministic:
		if len(r.Checks) == 0 {
			return fmt.Errorf(
				"debrief: Recipe.Validate: recipe %q: Class A (deterministic) requires at least one check (the checks are the finding)",
				r.Name)
		}
		if r.Question != "" {
			return fmt.Errorf(
				"debrief: Recipe.Validate: recipe %q: Class A (deterministic) must not carry a Question — Hylla embeds no judgment (§1.1.20)",
				r.Name)
		}
	case RecipeClassSemantic:
		if r.Question == "" {
			return fmt.Errorf(
				"debrief: Recipe.Validate: recipe %q: Class B (semantic) requires a non-empty Question for the consumer's agent to answer",
				r.Name)
		}
	}
	return nil
}

// knownChecksList renders the five §6.12 categories in a stable order for error
// messages.
func knownChecksList() string {
	return fmt.Sprintf("%s, %s, %s, %s, %s",
		CheckLint, CheckVet, CheckDeadCode, CheckLeak, CheckSecurity)
}

// RecipeSet is an immutable, name-indexed registry of validated recipes — the
// loaded `.hylla/debriefs/` set. Construct it with NewRecipeSet, which validates
// every recipe and rejects duplicate names; look a recipe up by name with Get.
type RecipeSet struct {
	byName map[string]Recipe
}

// NewRecipeSet validates every recipe and indexes them by name, failing loud
// (SPEC §1.1.5) on the first invalid recipe or on a duplicate name. A duplicate
// recipe name in `.hylla/debriefs/` is ambiguous — two configs claiming the same
// `hylla_debrief_run` recipe name at MCP time — and is a configuration error, never a
// last-write-wins silent override.
func NewRecipeSet(recipes ...Recipe) (*RecipeSet, error) {
	byName := make(map[string]Recipe, len(recipes))
	for _, r := range recipes {
		if err := r.Validate(); err != nil {
			return nil, fmt.Errorf("debrief: NewRecipeSet: %w", err)
		}
		if _, dup := byName[r.Name]; dup {
			return nil, fmt.Errorf("debrief: NewRecipeSet: duplicate recipe name %q", r.Name)
		}
		byName[r.Name] = r
	}
	return &RecipeSet{byName: byName}, nil
}

// Get returns the recipe registered under name. It fails loud with a wrapped
// ErrUnknownRecipe when no recipe carries that name — an agent invoking an
// unknown recipe name via `hylla_debrief_run` is a hard error, never a no-op (SPEC §6.13).
func (s *RecipeSet) Get(name string) (Recipe, error) {
	r, ok := s.byName[name]
	if !ok {
		return Recipe{}, fmt.Errorf("debrief: RecipeSet.Get: %w: %q", ErrUnknownRecipe, name)
	}
	return r, nil
}

// Names returns the registered recipe names in sorted order. Deterministic
// ordering keeps callers (e.g. hylla_debrief_list MCP tool enumeration) stable.
func (s *RecipeSet) Names() []string {
	names := make([]string, 0, len(s.byName))
	for n := range s.byName {
		names = append(names, n)
	}
	sort.Strings(names)
	return names
}
