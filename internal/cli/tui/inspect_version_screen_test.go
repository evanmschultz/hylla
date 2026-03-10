// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"testing"

	tea "github.com/charmbracelet/bubbletea"
)

// TestInspectVersionBranch_Defaults verifies branch selection defaults to main when empty.
func TestInspectVersionBranch_Defaults(t *testing.T) {
	service := &stubService{}
	plan := InspectPlan{RepoURL: "https://github.com/acme/repo.git"}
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

// TestInspectVersionBranch_AdvanceToVersion verifies branch selection advances to version list when tags exist.
func TestInspectVersionBranch_AdvanceToVersion(t *testing.T) {
	service := &stubService{}
	plan := InspectPlan{RepoURL: "https://github.com/acme/repo.git"}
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

// TestInspectVersionBranch_AdvanceToCommit verifies branch selection advances to commit list when tags are unavailable.
func TestInspectVersionBranch_AdvanceToCommit(t *testing.T) {
	service := &stubService{}
	plan := InspectPlan{RepoURL: "https://github.com/acme/repo.git"}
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

// TestInspectVersionPicker_SelectVersion verifies selecting a version row sets plan.Version.
func TestInspectVersionPicker_SelectVersion(t *testing.T) {
	service := &stubService{
		startInspectFn: func(plan InspectPlan) (*InspectInstance, error) {
			return &InspectInstance{ID: "inspect-1"}, nil
		},
	}
	plan := InspectPlan{RepoURL: "https://github.com/acme/repo.git"}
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

// TestInspectVersionPicker_UseCommitFromVersionStep verifies users can pivot from version flow to hash flow.
func TestInspectVersionPicker_UseCommitFromVersionStep(t *testing.T) {
	service := &stubService{}
	plan := InspectPlan{RepoURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{
		Versioned: true,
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
	plan := InspectPlan{RepoURL: "https://github.com/acme/repo.git"}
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
	service := &stubService{
		resolveCommitsFn: func(_, _ string, limit int) ([]RepoCommitOption, error) {
			observedLimit = limit
			return []RepoCommitOption{{Hash: "3b93b3b1", Display: "3b93b3b1 latest"}}, nil
		},
	}
	plan := InspectPlan{RepoURL: "https://github.com/acme/repo.git", RunID: "run-1"}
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
}

// TestInspectVersionCustomRef_InvalidVersion verifies invalid manual version input does not update the plan.
func TestInspectVersionCustomRef_InvalidVersion(t *testing.T) {
	plan := InspectPlan{RepoURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{Versioned: true}
	screen := newInspectVersionScreen(&stubService{}, plan, info, "", false).(*inspectVersionScreen)
	screen.customRefIsVersion = true
	screen.customRef = "0.4.0"
	_, _ = screen.handleCustomRef()
	if screen.plan.Version != "" {
		t.Fatalf("expected version to remain unset, got %q", screen.plan.Version)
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
	plan := InspectPlan{RepoURL: "https://github.com/acme/repo.git"}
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
			RepoURL: "https://github.com/acme/repo.git",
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
