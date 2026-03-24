// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"errors"
	"strings"
	"testing"

	tea "github.com/charmbracelet/bubbletea"
)

// TestInspectVersionBranch_Defaults verifies branch selection defaults to main when empty.
func TestInspectVersionBranch_Defaults(t *testing.T) {
	service := &stubService{}
	plan := InspectPlan{SourceURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{
		Versioned:     true,
		DefaultBranch: "main",
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
	}
	screen := newInspectVersionScreen(service, plan, info, "", false).(*inspectVersionScreen)
	if screen.step != inspectVersionBranch {
		t.Fatalf("step = %v, want branch step", screen.step)
	}
	if screen.choice != "main" {
		t.Fatalf("branch choice = %q, want %q", screen.choice, "main")
	}
}

// TestInspectVersionBranch_DefaultsToHeadFallback verifies repos without a resolvable default branch fall back to HEAD semantics.
func TestInspectVersionBranch_DefaultsToHeadFallback(t *testing.T) {
	service := &stubService{}
	screen := newInspectVersionScreen(service, InspectPlan{SourceURL: "https://github.com/acme/repo.git"}, RepoVersionOptions{
		Versioned: false,
	}, "", false).(*inspectVersionScreen)
	if screen.choice != "HEAD" {
		t.Fatalf("branch choice = %q, want HEAD", screen.choice)
	}
	if len(screen.info.BranchOptions) != 1 {
		t.Fatalf("branch options len = %d, want 1", len(screen.info.BranchOptions))
	}
	if screen.info.BranchOptions[0].Display != "HEAD (current checkout)" {
		t.Fatalf("branch display = %q, want HEAD fallback label", screen.info.BranchOptions[0].Display)
	}
	if screen.info.DefaultBranch != "" {
		t.Fatalf("default branch = %q, want empty for HEAD fallback", screen.info.DefaultBranch)
	}
	screen.step = inspectVersionSelect
	screen.buildForm()
	if screen.form == nil {
		t.Fatalf("expected select form to be built")
	}
}

// TestInspectVersionBranch_AdvanceToVersion verifies branch selection advances to version list when tags exist.
func TestInspectVersionBranch_AdvanceToVersion(t *testing.T) {
	service := &stubService{}
	plan := InspectPlan{SourceURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{
		Versioned:     true,
		DefaultBranch: "main",
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
		VersionOptions: []RepoVersionOption{
			{Version: "v0.5.0", Display: "v0.5.0"},
		},
	}
	screen := newInspectVersionScreen(service, plan, info, "", false).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	if screen.step != inspectVersionVersion {
		t.Fatalf("step = %v, want version step", screen.step)
	}
	if screen.plan.Branch != "main" {
		t.Fatalf("plan branch = %q, want %q", screen.plan.Branch, "main")
	}
}

// TestInspectVersionBranch_RefreshesBranchScopedInfo verifies branch selection reloads version metadata for the selected branch.
func TestInspectVersionBranch_RefreshesBranchScopedInfo(t *testing.T) {
	observedBranch := ""
	service := &stubService{
		resolveVersionFn: func(_, _, branch string) (RepoVersionOptions, error) {
			observedBranch = branch
			return RepoVersionOptions{
				RunID:         "run-2",
				Versioned:     true,
				DefaultBranch: "main",
				BranchOptions: []RepoBranchOption{
					{Name: "main", Display: "main (default)"},
					{Name: "release/v1", Display: "release/v1"},
				},
				VersionOptions: []RepoVersionOption{
					{Version: "v1.0.0", Display: "v1.0.0"},
				},
				CommitOptions: []RepoCommitOption{
					{Hash: "feedface", Display: "feedface release tip"},
				},
			}, nil
		},
	}
	screen := newInspectVersionScreen(service, InspectPlan{
		SourceURL: "https://github.com/acme/repo.git",
		RunID:     "run-1",
	}, RepoVersionOptions{
		Versioned:     true,
		DefaultBranch: "main",
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}, {Name: "release/v1", Display: "release/v1"}},
		VersionOptions: []RepoVersionOption{
			{Version: "v0.5.0", Display: "v0.5.0"},
		},
	}, "", false).(*inspectVersionScreen)
	screen.choice = "release/v1"
	_, _ = screen.handleBranch()
	if observedBranch != "release/v1" {
		t.Fatalf("observed branch = %q, want %q", observedBranch, "release/v1")
	}
	if screen.plan.Branch != "release/v1" {
		t.Fatalf("plan branch = %q, want %q", screen.plan.Branch, "release/v1")
	}
	if screen.plan.RunID != "run-2" {
		t.Fatalf("plan run id = %q, want %q", screen.plan.RunID, "run-2")
	}
	if got := screen.info.VersionOptions[0].Version; got != "v1.0.0" {
		t.Fatalf("version option = %q, want %q", got, "v1.0.0")
	}
	if got := screen.commitOptions[0].Hash; got != "feedface" {
		t.Fatalf("commit option hash = %q, want %q", got, "feedface")
	}
}

// TestInspectVersionBranch_NonDefaultBranchDefaultsToBranchHead verifies non-default branches default the version picker to branch HEAD instead of the first reachable tag.
func TestInspectVersionBranch_NonDefaultBranchDefaultsToBranchHead(t *testing.T) {
	screen := newInspectVersionScreen(nil, InspectPlan{
		SourceURL: "https://github.com/acme/repo.git",
	}, RepoVersionOptions{
		Versioned:     true,
		DefaultBranch: "main",
		BranchOptions: []RepoBranchOption{
			{Name: "main", Display: "main (default)"},
			{Name: "release/v1", Display: "release/v1"},
		},
		VersionOptions: []RepoVersionOption{
			{Version: "v1.0.0", Display: "v1.0.0"},
		},
	}, "", false).(*inspectVersionScreen)
	screen.choice = "release/v1"
	_, _ = screen.handleBranch()
	if screen.step != inspectVersionVersion {
		t.Fatalf("step = %v, want version step", screen.step)
	}
	if screen.commitChoice != inspectVersionBranchHeadChoice {
		t.Fatalf("commitChoice = %q, want %q", screen.commitChoice, inspectVersionBranchHeadChoice)
	}
}

// TestInspectVersionBranch_DefaultBranchDefaultsToCurrentPackageVersion verifies default-branch selection prefers the current package version when available.
func TestInspectVersionBranch_DefaultBranchDefaultsToCurrentPackageVersion(t *testing.T) {
	screen := newInspectVersionScreen(nil, InspectPlan{
		SourceURL: "https://github.com/acme/repo.git",
	}, RepoVersionOptions{
		Versioned:             true,
		DefaultBranch:         "main",
		CurrentPackageVersion: "v2.0.1",
		BranchOptions: []RepoBranchOption{
			{Name: "main", Display: "main (default)"},
		},
		VersionOptions: []RepoVersionOption{
			{Version: "v2.0.1", Display: "v2.0.1"},
		},
	}, "", false).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	if screen.commitChoice != inspectVersionCurrentPackageChoice {
		t.Fatalf("commitChoice = %q, want %q", screen.commitChoice, inspectVersionCurrentPackageChoice)
	}
}

// TestInspectVersionBranch_MultiModuleDefaultsToBatch verifies multi-module repos default to latest-for-all.
func TestInspectVersionBranch_MultiModuleDefaultsToBatch(t *testing.T) {
	service := &stubService{}
	plan := InspectPlan{SourceURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{
		Versioned:     true,
		DefaultBranch: "main",
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
		VersionOptions: []RepoVersionOption{
			{Version: "input/v0.3.7", Display: "input/v0.3.7"},
			{Version: "term/v0.2.2", Display: "term/v0.2.2"},
		},
		ModuleLatestOptions: []RepoModuleLatestOption{
			{Module: "input", Version: "input/v0.3.7"},
			{Module: "term", Version: "term/v0.2.2"},
		},
	}
	screen := newInspectVersionScreen(service, plan, info, "", false).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	if screen.step != inspectVersionVersion {
		t.Fatalf("step = %v, want version step", screen.step)
	}
	if screen.commitChoice != inspectVersionAllModulesChoice {
		t.Fatalf("commitChoice = %q, want %q", screen.commitChoice, inspectVersionAllModulesChoice)
	}
}

// TestInspectVersionBranch_MixedRepoStillDefaultsToBatch verifies multi-module repos keep batch defaults even when a root package version exists.
func TestInspectVersionBranch_MixedRepoStillDefaultsToBatch(t *testing.T) {
	screen := newInspectVersionScreen(nil, InspectPlan{
		SourceURL: "https://github.com/acme/repo.git",
	}, RepoVersionOptions{
		Versioned:             true,
		DefaultBranch:         "main",
		CurrentPackageVersion: "v1.0.0",
		BranchOptions: []RepoBranchOption{
			{Name: "main", Display: "main (default)"},
		},
		VersionOptions: []RepoVersionOption{
			{Version: "v1.0.0", Display: "v1.0.0"},
			{Version: "input/v0.3.7", Display: "input/v0.3.7"},
			{Version: "term/v0.2.2", Display: "term/v0.2.2"},
		},
		ModuleLatestOptions: []RepoModuleLatestOption{
			{Module: "input", Version: "input/v0.3.7"},
			{Module: "term", Version: "term/v0.2.2"},
		},
	}, "", false).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	if screen.commitChoice != inspectVersionAllModulesChoice {
		t.Fatalf("commitChoice = %q, want %q", screen.commitChoice, inspectVersionAllModulesChoice)
	}
}

// TestInspectVersionBranch_AdvanceToCommit verifies branch selection advances to commit list when tags are unavailable.
func TestInspectVersionBranch_AdvanceToCommit(t *testing.T) {
	service := &stubService{}
	plan := InspectPlan{SourceURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{
		Versioned:     false,
		DefaultBranch: "main",
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
		CommitOptions: []RepoCommitOption{{Hash: "3b93b3b1", Display: "3b93b3b1 latest"}},
	}
	screen := newInspectVersionScreen(service, plan, info, "", false).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	if screen.step != inspectVersionCommit {
		t.Fatalf("step = %v, want commit step", screen.step)
	}
}

// TestInspectVersionPicker_SelectBranchHead verifies branch-head selection preserves branch lineage while clearing exact selector overrides.
func TestInspectVersionPicker_SelectBranchHead(t *testing.T) {
	selected := InspectPlan{}
	callbackCalled := false
	screen := newInspectVersionScreenWithNext(
		nil,
		InspectPlan{SourceURL: "https://github.com/acme/repo.git"},
		RepoVersionOptions{
			Versioned:     true,
			DefaultBranch: "main",
			BranchOptions: []RepoBranchOption{
				{Name: "main", Display: "main (default)"},
				{Name: "release/v1", Display: "release/v1"},
			},
			VersionOptions: []RepoVersionOption{
				{Version: "v1.0.0", Display: "v1.0.0"},
			},
		},
		"",
		false,
		func(plan InspectPlan) tea.Cmd {
			callbackCalled = true
			selected = plan
			return nil
		},
	).(*inspectVersionScreen)
	screen.choice = "release/v1"
	_, _ = screen.handleBranch()
	screen.commitChoice = inspectVersionBranchHeadChoice
	_, _ = screen.handleVersion()
	if !callbackCalled {
		t.Fatalf("expected branch-head selection callback")
	}
	if selected.Branch != "release/v1" {
		t.Fatalf("branch = %q, want %q", selected.Branch, "release/v1")
	}
	if selected.Ref != "" {
		t.Fatalf("ref = %q, want empty", selected.Ref)
	}
	if selected.Version != "" {
		t.Fatalf("version = %q, want empty", selected.Version)
	}
	if len(selected.BatchVersions) != 0 {
		t.Fatalf("batch versions = %#v, want empty", selected.BatchVersions)
	}
}

// TestInspectVersionPicker_SelectCurrentPackageVersion verifies selecting the current package version sets plan.Version.
func TestInspectVersionPicker_SelectCurrentPackageVersion(t *testing.T) {
	selected := InspectPlan{}
	callbackCalled := false
	screen := newInspectVersionScreenWithNext(
		nil,
		InspectPlan{SourceURL: "https://github.com/acme/repo.git"},
		RepoVersionOptions{
			Versioned:             true,
			DefaultBranch:         "main",
			CurrentPackageVersion: "v2.0.1",
			BranchOptions: []RepoBranchOption{
				{Name: "main", Display: "main (default)"},
			},
			VersionOptions: []RepoVersionOption{
				{Version: "v2.0.1", Display: "v2.0.1"},
			},
		},
		"",
		false,
		func(plan InspectPlan) tea.Cmd {
			callbackCalled = true
			selected = plan
			return nil
		},
	).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	screen.commitChoice = inspectVersionCurrentPackageChoice
	_, _ = screen.handleVersion()
	if !callbackCalled {
		t.Fatalf("expected current package version selection callback")
	}
	if selected.Version != "v2.0.1" {
		t.Fatalf("version = %q, want v2.0.1", selected.Version)
	}
	if selected.Ref != "" {
		t.Fatalf("ref = %q, want empty", selected.Ref)
	}
}

// TestInspectVersionPicker_SelectVersion verifies selecting a version row sets plan.Version.
func TestInspectVersionPicker_SelectVersion(t *testing.T) {
	service := &stubService{
		startInspectFn: func(plan InspectPlan) (*InspectInstance, error) {
			return &InspectInstance{ID: "inspect-1"}, nil
		},
	}
	plan := InspectPlan{SourceURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{
		Versioned: true,
		VersionOptions: []RepoVersionOption{
			{Version: "v0.5.0", Hash: "b930df0", Display: "v0.5.0  b930df0  feat: add alpha normalize helper"},
		},
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
	}
	screen := newInspectVersionScreen(service, plan, info, "", false).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	screen.commitChoice = "version:v0.5.0"
	_, _ = screen.handleVersion()
	if screen.plan.Version != "v0.5.0" {
		t.Fatalf("expected selected version, got %q", screen.plan.Version)
	}
	if screen.plan.Ref != "" {
		t.Fatalf("expected ref to be cleared for version selection, got %q", screen.plan.Ref)
	}
}

// TestInspectVersionPicker_BranchHeadLabelShowsPackageRelation verifies branch-head copy exposes current-package-version state.
func TestInspectVersionPicker_BranchHeadLabelShowsPackageRelation(t *testing.T) {
	screen := newInspectVersionScreen(nil, InspectPlan{
		SourceURL: "https://github.com/acme/repo.git",
	}, RepoVersionOptions{
		Versioned:             true,
		DefaultBranch:         "main",
		CurrentPackageVersion: "v2.0.1",
		BranchHeadRelation:    RepoVersionHeadRelationAhead,
		BranchHeadAhead:       5,
		BranchOptions: []RepoBranchOption{
			{Name: "main", Display: "main (default)"},
		},
		VersionOptions: []RepoVersionOption{
			{Version: "v2.0.1", Display: "v2.0.1"},
		},
	}, "", false).(*inspectVersionScreen)
	screen.choice = "main"
	label := screen.branchHeadOptionLabel()
	if !strings.Contains(label, "development, 5 commits ahead") {
		t.Fatalf("label = %q, want development/ahead copy", label)
	}
	if !strings.Contains(label, "current package version v2.0.1") {
		t.Fatalf("label = %q, want current package version copy", label)
	}
}

// TestShouldOfferLatestTagOption_DedupesCurrentPackageVersion verifies the latest-tag row is hidden when it duplicates the current package version.
func TestShouldOfferLatestTagOption_DedupesCurrentPackageVersion(t *testing.T) {
	if shouldOfferLatestTagOption("v2.0.1", "", "v2.0.1") {
		t.Fatalf("expected duplicate current package version to suppress latest tag row")
	}
	if shouldOfferLatestTagOption("v2.0.1", "v2.0.1", "") {
		t.Fatalf("expected duplicate latest release to suppress latest tag row")
	}
	if !shouldOfferLatestTagOption("v2.0.1-rc.1", "", "") {
		t.Fatalf("expected distinct latest tag to remain available")
	}
}

// TestInspectVersionPicker_UseCommitFromVersionStep verifies users can pivot from version flow to hash flow.
func TestInspectVersionPicker_UseCommitFromVersionStep(t *testing.T) {
	service := &stubService{}
	plan := InspectPlan{SourceURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{
		Versioned:     true,
		DefaultBranch: "main",
		VersionOptions: []RepoVersionOption{
			{Version: "v0.5.0", Display: "v0.5.0"},
		},
		CommitOptions: []RepoCommitOption{
			{Hash: "3b93b3b1", Display: "3b93b3b1 latest"},
		},
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
	}
	screen := newInspectVersionScreen(service, plan, info, "", false).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	screen.commitChoice = "__use_commit__"
	_, _ = screen.handleVersion()
	if screen.step != inspectVersionCommit {
		t.Fatalf("step = %v, want commit step", screen.step)
	}
}

// TestInspectVersionCommitPicker_Select verifies selecting a commit row sets plan.Ref.
func TestInspectVersionCommitPicker_Select(t *testing.T) {
	service := &stubService{
		startInspectFn: func(plan InspectPlan) (*InspectInstance, error) {
			return &InspectInstance{ID: "inspect-1"}, nil
		},
	}
	plan := InspectPlan{SourceURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{
		Versioned: true,
		CommitOptions: []RepoCommitOption{
			{Hash: "3b93b3b1", Display: "3b93b3b1 (HEAD -> main) latest"},
		},
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
	}
	screen := newInspectVersionScreen(service, plan, info, "", false).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	screen.step = inspectVersionCommit
	screen.buildForm()
	screen.commitChoice = "commit:3b93b3b1"
	_, _ = screen.handleCommit()
	if screen.plan.Ref != "3b93b3b1" {
		t.Fatalf("expected selected commit ref, got %q", screen.plan.Ref)
	}
}

// TestInspectVersionCommitPicker_ShowMore verifies commit pagination increments by five.
func TestInspectVersionCommitPicker_ShowMore(t *testing.T) {
	observedLimit := 0
	observedBranch := ""
	service := &stubService{
		resolveCommitsFn: func(_, _, branch string, limit int) ([]RepoCommitOption, error) {
			observedBranch = branch
			observedLimit = limit
			return []RepoCommitOption{{Hash: "3b93b3b1", Display: "3b93b3b1 latest"}}, nil
		},
	}
	plan := InspectPlan{SourceURL: "https://github.com/acme/repo.git", RunID: "run-1"}
	info := RepoVersionOptions{
		Versioned:     false,
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
	}
	screen := newInspectVersionScreen(service, plan, info, "", false).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	screen.step = inspectVersionCommit
	screen.buildForm()
	screen.commitChoice = "more"
	_, _ = screen.handleCommit()
	if screen.commitLimit != 10 {
		t.Fatalf("expected commit limit 10, got %d", screen.commitLimit)
	}
	if observedLimit != 10 {
		t.Fatalf("expected resolve commits limit 10, got %d", observedLimit)
	}
	if observedBranch != "main" {
		t.Fatalf("expected branch-scoped commit lookup for main, got %q", observedBranch)
	}
}

// TestInspectVersionCustomRef_InvalidVersion verifies invalid manual version input does not update the plan.
func TestInspectVersionCustomRef_InvalidVersion(t *testing.T) {
	plan := InspectPlan{SourceURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{Versioned: true}
	screen := newInspectVersionScreen(&stubService{}, plan, info, "", false).(*inspectVersionScreen)
	screen.customRefIsVersion = true
	screen.customRef = "0.4.0"
	_, _ = screen.handleCustomRef()
	if screen.plan.Version != "" {
		t.Fatalf("expected version to remain unset, got %q", screen.plan.Version)
	}
}

// TestInspectVersionCustomRef_BranchAdvancesToVersion verifies manual branch entry reloads branch-scoped metadata before continuing.
func TestInspectVersionCustomRef_BranchAdvancesToVersion(t *testing.T) {
	observedBranch := ""
	startedInspect := false
	service := &stubService{
		startInspectFn: func(plan InspectPlan) (*InspectInstance, error) {
			startedInspect = true
			return &InspectInstance{ID: "inspect-1"}, nil
		},
		resolveVersionFn: func(_, _, branch string) (RepoVersionOptions, error) {
			observedBranch = branch
			return RepoVersionOptions{
				RunID:         "run-2",
				Versioned:     true,
				DefaultBranch: "main",
				BranchOptions: []RepoBranchOption{
					{Name: "main", Display: "main (default)"},
					{Name: "release/v1", Display: "release/v1"},
				},
				VersionOptions: []RepoVersionOption{
					{Version: "v1.2.3", Display: "v1.2.3"},
				},
			}, nil
		},
	}
	screen := newInspectVersionScreen(service, InspectPlan{
		SourceURL: "https://github.com/acme/repo.git",
		RunID:     "run-1",
	}, RepoVersionOptions{
		Versioned:     true,
		DefaultBranch: "main",
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
	}, "", false).(*inspectVersionScreen)
	screen.customRefIsBranch = true
	screen.customRef = "release/v1"
	_, _ = screen.handleCustomRef()
	if observedBranch != "release/v1" {
		t.Fatalf("resolved branch = %q, want %q", observedBranch, "release/v1")
	}
	if screen.step != inspectVersionVersion {
		t.Fatalf("step = %v, want version step", screen.step)
	}
	if screen.plan.Branch != "release/v1" {
		t.Fatalf("plan branch = %q, want %q", screen.plan.Branch, "release/v1")
	}
	if screen.plan.Ref != "" {
		t.Fatalf("plan ref = %q, want empty", screen.plan.Ref)
	}
	if screen.plan.RunID != "run-2" {
		t.Fatalf("plan runID = %q, want %q", screen.plan.RunID, "run-2")
	}
	if startedInspect {
		t.Fatalf("did not expect manual branch entry to start ingest")
	}
}

// TestInspectVersionCustomRef_BranchErrorShowsModal verifies manual branch lookup failures surface a user-facing error.
func TestInspectVersionCustomRef_BranchErrorShowsModal(t *testing.T) {
	service := &stubService{
		resolveVersionFn: func(_, _, _ string) (RepoVersionOptions, error) {
			return RepoVersionOptions{}, errors.New("branch not found")
		},
	}
	screen := newInspectVersionScreen(service, InspectPlan{
		SourceURL: "https://github.com/acme/repo.git",
		RunID:     "run-1",
	}, RepoVersionOptions{
		Versioned:     true,
		DefaultBranch: "main",
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
	}, "", false).(*inspectVersionScreen)
	screen.customRefIsBranch = true
	screen.customRef = "does-not-exist"
	_, cmd := screen.handleCustomRef()
	if cmd == nil {
		t.Fatalf("expected error command")
	}
	msg := cmd()
	batchMsg, ok := msg.(tea.BatchMsg)
	if !ok {
		t.Fatalf("expected tea.BatchMsg, got %T", msg)
	}
	if len(batchMsg) != 2 {
		t.Fatalf("batch msg len = %d, want 2", len(batchMsg))
	}
	if _, ok := batchMsg[1]().(openModalMsg); !ok {
		t.Fatalf("expected error modal message, got %T", batchMsg[1]())
	}
}

// TestInspectVersionPicker_AfterSelectCallback verifies picker can hand off to next screen without starting ingest.
func TestInspectVersionPicker_AfterSelectCallback(t *testing.T) {
	startedInspect := false
	service := &stubService{
		startInspectFn: func(plan InspectPlan) (*InspectInstance, error) {
			startedInspect = true
			return &InspectInstance{ID: "inspect-1"}, nil
		},
	}
	callbackCalled := false
	plan := InspectPlan{SourceURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{
		Versioned: true,
		VersionOptions: []RepoVersionOption{
			{Version: "v0.5.0", Display: "v0.5.0"},
		},
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
	}
	screen := newInspectVersionScreenWithNext(
		service,
		plan,
		info,
		"",
		false,
		func(selected InspectPlan) tea.Cmd {
			callbackCalled = true
			if selected.Version != "v0.5.0" {
				t.Fatalf("selected version = %q", selected.Version)
			}
			return nil
		},
	).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	screen.commitChoice = "version:v0.5.0"
	_, _ = screen.handleVersion()
	if !callbackCalled {
		t.Fatalf("expected callback to be called")
	}
	if startedInspect {
		t.Fatalf("did not expect StartInspect when callback is configured")
	}
}

// TestInspectVersionPicker_LatestForAllModules verifies batch module selection is carried into the next screen plan.
func TestInspectVersionPicker_LatestForAllModules(t *testing.T) {
	service := &stubService{}
	callbackCalled := false
	plan := InspectPlan{SourceURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{
		Versioned:     true,
		DefaultBranch: "main",
		VersionOptions: []RepoVersionOption{
			{Version: "input/v0.3.7", Display: "input/v0.3.7"},
			{Version: "term/v0.2.2", Display: "term/v0.2.2"},
		},
		ModuleLatestOptions: []RepoModuleLatestOption{
			{Module: "input", Version: "input/v0.3.7"},
			{Module: "term", Version: "term/v0.2.2"},
		},
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
	}
	screen := newInspectVersionScreenWithNext(
		service,
		plan,
		info,
		"",
		false,
		func(selected InspectPlan) tea.Cmd {
			callbackCalled = true
			if len(selected.BatchVersions) != 2 {
				t.Fatalf("batch versions len = %d, want 2", len(selected.BatchVersions))
			}
			if selected.Version != "" || selected.Ref != "" {
				t.Fatalf("expected batch selection to clear Version/Ref, got version=%q ref=%q", selected.Version, selected.Ref)
			}
			return nil
		},
	).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	screen.commitChoice = inspectVersionAllModulesChoice
	_, _ = screen.handleVersion()
	if !callbackCalled {
		t.Fatalf("expected callback to be called")
	}
}

// TestInspectVersionPicker_LatestForAllModulesRequiresVersions verifies the batch option errors when no module versions are available.
func TestInspectVersionPicker_LatestForAllModulesRequiresVersions(t *testing.T) {
	screen := newInspectVersionScreen(&stubService{}, InspectPlan{
		SourceURL: "https://github.com/acme/repo.git",
	}, RepoVersionOptions{
		Versioned:     true,
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
	}, "", false).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	screen.commitChoice = inspectVersionAllModulesChoice
	_, cmd := screen.handleVersion()
	if cmd == nil {
		t.Fatalf("expected error command")
	}
	msg := cmd()
	batchMsg, ok := msg.(tea.BatchMsg)
	if !ok {
		t.Fatalf("expected tea.BatchMsg, got %T", msg)
	}
	if len(batchMsg) != 2 {
		t.Fatalf("batch msg len = %d, want 2", len(batchMsg))
	}
	if _, ok := batchMsg[1]().(openModalMsg); !ok {
		t.Fatalf("expected error modal message, got %T", batchMsg[1]())
	}
}

// TestInspectVersionPicker_SelectVersionClearsBatchVersions verifies single-version selection resets prior batch state.
func TestInspectVersionPicker_SelectVersionClearsBatchVersions(t *testing.T) {
	service := &stubService{
		startInspectFn: func(plan InspectPlan) (*InspectInstance, error) {
			return &InspectInstance{ID: "inspect-1"}, nil
		},
	}
	screen := newInspectVersionScreen(service, InspectPlan{
		SourceURL:     "https://github.com/acme/repo.git",
		BatchVersions: []string{"input/v0.3.7"},
	}, RepoVersionOptions{
		Versioned: true,
		VersionOptions: []RepoVersionOption{
			{Version: "v0.5.0", Display: "v0.5.0"},
		},
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
	}, "", false).(*inspectVersionScreen)
	screen.choice = "main"
	_, _ = screen.handleBranch()
	screen.commitChoice = "version:v0.5.0"
	_, _ = screen.handleVersion()
	if len(screen.plan.BatchVersions) != 0 {
		t.Fatalf("batch versions len = %d, want 0", len(screen.plan.BatchVersions))
	}
	if screen.plan.Version != "v0.5.0" {
		t.Fatalf("version = %q, want %q", screen.plan.Version, "v0.5.0")
	}
}

// TestInspectVersionScreen_HandleBack verifies Esc navigates to the previous picker step using history.
func TestInspectVersionScreen_HandleBack(t *testing.T) {
	screen := &inspectVersionScreen{
		step:        inspectVersionCommit,
		stepHistory: []inspectVersionStep{inspectVersionBranch, inspectVersionVersion},
	}
	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected back handler to consume commit step")
	}
	if cmd == nil {
		t.Fatalf("expected form init command")
	}
	if screen.step != inspectVersionVersion {
		t.Fatalf("step = %v, want version step", screen.step)
	}
}

// TestInspectVersionScreen_HandleBack_NoHistoryPopsScreen verifies Esc avoids inferred step jumps without history.
func TestInspectVersionScreen_HandleBack_NoHistoryPopsScreen(t *testing.T) {
	screen := &inspectVersionScreen{
		step: inspectVersionCommit,
	}
	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected back handler to consume commit step")
	}
	if cmd == nil {
		t.Fatalf("expected pop screen command")
	}
	msg := cmd()
	if _, ok := msg.(popScreenMsg); !ok {
		t.Fatalf("expected popScreenMsg, got %T", msg)
	}
}

// TestInspectVersionScreen_HandleBack_FromBranchToSource verifies Esc on branch picker returns to source screen.
func TestInspectVersionScreen_HandleBack_FromBranchToSource(t *testing.T) {
	screen := &inspectVersionScreen{
		service: &stubService{},
		plan: InspectPlan{
			SourceURL: "https://github.com/acme/repo.git",
		},
		step: inspectVersionBranch,
	}
	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected branch back to be handled")
	}
	if cmd == nil {
		t.Fatalf("expected pop screen command")
	}
	msg := cmd()
	if _, ok := msg.(popScreenMsg); !ok {
		t.Fatalf("expected popScreenMsg, got %T", msg)
	}
}

// TestInspectVersionScreen_HandleBack_VersionFromCommitHistory verifies Esc reverses commit->version transitions.
func TestInspectVersionScreen_HandleBack_VersionFromCommitHistory(t *testing.T) {
	screen := &inspectVersionScreen{
		step:        inspectVersionVersion,
		stepHistory: []inspectVersionStep{inspectVersionBranch, inspectVersionCommit},
	}
	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected back handler to consume version step")
	}
	if cmd == nil {
		t.Fatalf("expected form init command")
	}
	if screen.step != inspectVersionCommit {
		t.Fatalf("step = %v, want commit step", screen.step)
	}
}

// TestInspectVersionScreen_HandleBack_CustomRefFromSelectHistory verifies Esc reverses select->custom transitions.
func TestInspectVersionScreen_HandleBack_CustomRefFromSelectHistory(t *testing.T) {
	screen := &inspectVersionScreen{
		step:               inspectVersionCustomRef,
		stepHistory:        []inspectVersionStep{inspectVersionBranch, inspectVersionSelect},
		customRefIsVersion: false,
		customRefIsBranch:  false,
	}
	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected back handler to consume custom step")
	}
	if cmd == nil {
		t.Fatalf("expected form init command")
	}
	if screen.step != inspectVersionSelect {
		t.Fatalf("step = %v, want select step", screen.step)
	}
}
