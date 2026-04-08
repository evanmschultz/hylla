// Package enrichment verifies enrichment scheduling helpers.
package enrichment

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestBuildBlockGroups_FiltersAncestorDeps verifies parent dependencies are not scheduled for child blocks.
func TestBuildBlockGroups_FiltersAncestorDeps(t *testing.T) {
	structID := "example.com/mod/Greeter"
	methodID := "example.com/mod/Greeter.Say"
	greetID := "example.com/mod/Greet"

	inputs := map[string]core.EnrichmentInput{
		structID: {
			ID:                     structID,
			BlockKind:              core.BlockKindStruct,
			ParentID:               "example.com/mod/pkg",
			ChildIDs:               []string{methodID},
			SummaryContextIDs:      []string{methodID},
			SummaryChildContextIDs: []string{methodID},
		},
		methodID: {
			ID:                   methodID,
			BlockKind:            core.BlockKindMethod,
			ParentID:             structID,
			DepsProject:          []string{structID, greetID},
			SummaryContextIDs:    []string{greetID},
			SummaryDepProjectIDs: []string{greetID},
		},
		greetID: {
			ID:        greetID,
			BlockKind: core.BlockKindFunc,
			ParentID:  "example.com/mod/pkg",
		},
	}
	taskIDs := map[string]struct{}{
		structID: {},
		methodID: {},
		greetID:  {},
	}

	groups, blockToWork := buildBlockGroups(inputs, taskIDs)
	groupByID := make(map[string]*workItem, len(groups))
	for _, group := range groups {
		assignBlockDependencies(group, blockToWork, taskIDs)
		groupByID[group.ID] = group
	}

	structGroup := groupByID[blockToWork[structID]]
	methodGroup := groupByID[blockToWork[methodID]]
	greetGroup := groupByID[blockToWork[greetID]]
	if structGroup == nil || methodGroup == nil || greetGroup == nil {
		t.Fatalf("expected groups for struct, method, and greet blocks")
	}

	if containsString(methodGroup.summaryContextIDs(), structID) {
		t.Fatalf("expected method context to skip ancestor %s", structID)
	}
	if !containsString(methodGroup.DependencyContextIDs, greetID) {
		t.Fatalf("expected method context to include dependency %s", greetID)
	}
	if !containsString(structGroup.ChildContextIDs, methodID) {
		t.Fatalf("expected struct context to include child %s", methodID)
	}

	if !containsString(methodGroup.Deps, greetGroup.ID) {
		t.Fatalf("expected method deps to include greet group %s", greetGroup.ID)
	}
	if containsString(methodGroup.Deps, structGroup.ID) {
		t.Fatalf("expected method deps to skip ancestor group %s", structGroup.ID)
	}
	if !containsString(structGroup.Deps, methodGroup.ID) {
		t.Fatalf("expected struct deps to include child group %s", methodGroup.ID)
	}
}

// TestBuildBlockGroups_FiltersTransitiveAncestorDeps verifies transitive ancestor cycles are excluded.
func TestBuildBlockGroups_FiltersTransitiveAncestorDeps(t *testing.T) {
	typeID := "example.com/mod/AggregateStatus"
	methodID := "example.com/mod/AggregateStatus.Validate"
	constID := "example.com/mod/AggregateStatusFailure"

	inputs := map[string]core.EnrichmentInput{
		typeID: {
			ID:                     typeID,
			BlockKind:              core.BlockKindTypeAlias,
			ParentID:               "example.com/mod/pkg",
			ChildIDs:               []string{methodID},
			SummaryContextIDs:      []string{methodID},
			SummaryChildContextIDs: []string{methodID},
		},
		methodID: {
			ID:                   methodID,
			BlockKind:            core.BlockKindMethod,
			ParentID:             typeID,
			DepsProject:          []string{constID},
			SummaryContextIDs:    nil,
			SummaryDepProjectIDs: nil,
		},
		constID: {
			ID:          constID,
			BlockKind:   core.BlockKindConst,
			ParentID:    "example.com/mod/pkg",
			DepsProject: []string{typeID},
		},
	}
	taskIDs := map[string]struct{}{
		typeID:   {},
		methodID: {},
		constID:  {},
	}

	groups, blockToWork := buildBlockGroups(inputs, taskIDs)
	groupByID := make(map[string]*workItem, len(groups))
	for _, group := range groups {
		assignBlockDependencies(group, blockToWork, taskIDs)
		groupByID[group.ID] = group
	}

	typeGroup := groupByID[blockToWork[typeID]]
	methodGroup := groupByID[blockToWork[methodID]]
	constGroup := groupByID[blockToWork[constID]]
	if typeGroup == nil || methodGroup == nil || constGroup == nil {
		t.Fatalf("expected groups for type, method, and const blocks")
	}

	if !containsString(typeGroup.ChildContextIDs, methodID) {
		t.Fatalf("expected type context to include child %s", methodID)
	}
	if !containsString(typeGroup.Deps, methodGroup.ID) {
		t.Fatalf("expected type deps to include child group %s", methodGroup.ID)
	}
	if containsString(methodGroup.summaryContextIDs(), constID) {
		t.Fatalf("expected method context to skip transitive ancestor dep %s", constID)
	}
	if containsString(methodGroup.Deps, constGroup.ID) {
		t.Fatalf("expected method deps to skip const group %s", constGroup.ID)
	}
}

// TestBuildBlockGroups_SeparatesExternalDocSelection verifies raw external dependency candidates do not become merged summary context.
func TestBuildBlockGroups_SeparatesExternalDocSelection(t *testing.T) {
	t.Parallel()

	blockID := "example.com/mod/Do"
	inputs := map[string]core.EnrichmentInput{
		blockID: {
			ID:                      blockID,
			BlockKind:               core.BlockKindFunc,
			ParentID:                "example.com/mod/pkg",
			DepsStdlib:              []string{"fmt", "testing"},
			DepsThirdParty:          []string{"github.com/acme/prod", "github.com/acme/testhelper"},
			SummaryContextIDs:       nil,
			SummaryDepStdlibIDs:     []string{"fmt"},
			SummaryDepThirdPartyIDs: []string{"github.com/acme/prod"},
		},
	}
	taskIDs := map[string]struct{}{blockID: {}}

	groups, _ := buildBlockGroups(inputs, taskIDs)
	if len(groups) != 1 {
		t.Fatalf("expected one block group, got %d", len(groups))
	}
	group := groups[0]
	if len(group.SummaryContextIDs) != 0 {
		t.Fatalf("expected merged summary context to stay internal-only, got %v", group.SummaryContextIDs)
	}
	if !containsString(group.StdlibContextIDs, "fmt") || containsString(group.StdlibContextIDs, "testing") {
		t.Fatalf("unexpected selected stdlib context ids: %v", group.StdlibContextIDs)
	}
	if !containsString(group.ThirdPartyContextIDs, "github.com/acme/prod") || containsString(group.ThirdPartyContextIDs, "github.com/acme/testhelper") {
		t.Fatalf("unexpected selected third-party context ids: %v", group.ThirdPartyContextIDs)
	}
	if !containsString(group.CandidateStdlibContextIDs, "testing") || !containsString(group.CandidateThirdPartyContextIDs, "github.com/acme/testhelper") {
		t.Fatalf("expected raw external candidates to be preserved for logging, got stdlib=%v third_party=%v", group.CandidateStdlibContextIDs, group.CandidateThirdPartyContextIDs)
	}
}

// containsString reports whether a string slice contains the target.
func containsString(values []string, target string) bool {
	for _, value := range values {
		if value == target {
			return true
		}
	}
	return false
}
