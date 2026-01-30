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
			ID:        structID,
			BlockKind: core.BlockKindStruct,
			ParentID:  "example.com/mod/pkg",
			ChildIDs:  []string{methodID},
		},
		methodID: {
			ID:          methodID,
			BlockKind:   core.BlockKindMethod,
			ParentID:    structID,
			DepsProject: []string{structID, greetID},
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

	if containsString(methodGroup.ContextIDs, structID) {
		t.Fatalf("expected method context to skip ancestor %s", structID)
	}
	if !containsString(methodGroup.ContextIDs, greetID) {
		t.Fatalf("expected method context to include dependency %s", greetID)
	}
	if !containsString(structGroup.ContextIDs, methodID) {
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

// containsString reports whether a string slice contains the target.
func containsString(values []string, target string) bool {
	for _, value := range values {
		if value == target {
			return true
		}
	}
	return false
}
