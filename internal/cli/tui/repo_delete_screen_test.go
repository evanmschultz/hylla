// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"reflect"
	"strings"
	"testing"

	"github.com/charmbracelet/bubbles/list"
	tea "github.com/charmbracelet/bubbletea"
)

// TestRepoDeleteScreen_RepoSubmitLoadsScope verifies repo selection advances to scope choice.
func TestRepoDeleteScreen_RepoSubmitLoadsScope(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.repoDeleteOptionsFn = func() ([]RepoDeleteOption, error) {
		return []RepoDeleteOption{{ArtifactID: "github.com/acme/project", Display: "acme/project", BranchCount: 2, DefaultBranch: "main"}}, nil
	}
	service.repoDeletePreviewFn = func(repoID string) (RepoDeletePreview, error) {
		return RepoDeletePreview{
			ArtifactID:    repoID,
			DefaultBranch: "main",
			HasRepoIndex:  true,
			Branches: []RepoDeleteBranch{
				{Name: "feature/x", Display: "feature/x"},
				{Name: "main", Display: "main", CurrentSnapshot: 7, LastProcessedCommit: "abc1234"},
			},
		}, nil
	}
	screen := newRepoDeleteScreen(service).(*repoDeleteScreen)
	screen.SetSize(100, 32)

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd != nil {
		t.Fatalf("did not expect modal command on valid selection")
	}
	if screen.phase != repoDeletePhaseScopePicker {
		t.Fatalf("phase = %v, want scope picker", screen.phase)
	}
	if screen.preview.ArtifactID != "github.com/acme/project" {
		t.Fatalf("preview repo = %q, want github.com/acme/project", screen.preview.ArtifactID)
	}
}

// TestRepoDeleteScreen_HandleBackFromScopeReturnsRepoPicker verifies Esc backs out of scope choice.
func TestRepoDeleteScreen_HandleBackFromScopeReturnsRepoPicker(t *testing.T) {
	t.Parallel()
	screen := newRepoDeleteScreen(newStubServiceForTUI(t)).(*repoDeleteScreen)
	screen.phase = repoDeletePhaseScopePicker
	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected scope back action to be handled")
	}
	if cmd != nil {
		t.Fatalf("did not expect command when backing out of scope picker")
	}
	if screen.phase != repoDeletePhaseRepoPicker {
		t.Fatalf("phase = %v, want repo picker", screen.phase)
	}
}

// TestRepoDeleteScreen_HandleBackClearsFilter verifies Esc clears an active fuzzy filter before leaving the screen.
func TestRepoDeleteScreen_HandleBackClearsFilter(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.repoDeleteOptionsFn = func() ([]RepoDeleteOption, error) {
		return []RepoDeleteOption{
			{ArtifactID: "github.com/acme/project", Display: "acme/project"},
			{ArtifactID: "github.com/charmbracelet/x", Display: "charmbracelet/x"},
		}, nil
	}
	screen := newRepoDeleteScreen(service).(*repoDeleteScreen)
	screen.SetSize(100, 32)
	screen.list.SetFilterState(list.Filtering)
	screen.list.FilterInput.SetValue("char")

	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected filter clear to be handled")
	}
	if cmd != nil {
		_, nextCmd := screen.Update(cmd())
		if nextCmd != nil {
			t.Fatalf("did not expect follow-up command when clearing filter")
		}
	}
	if screen.list.FilterState() != list.Unfiltered {
		t.Fatalf("filter state = %v, want %v", screen.list.FilterState(), list.Unfiltered)
	}
	if strings.TrimSpace(screen.list.FilterValue()) != "" {
		t.Fatalf("filter value = %q, want empty", screen.list.FilterValue())
	}
}

// TestRepoDeleteScreen_ScopeBranchAdvancesToBranchPicker verifies the safer branch-delete path has an extra picker.
func TestRepoDeleteScreen_ScopeBranchAdvancesToBranchPicker(t *testing.T) {
	t.Parallel()
	screen := newRepoDeleteScreen(newStubServiceForTUI(t)).(*repoDeleteScreen)
	screen.preview = RepoDeletePreview{
		ArtifactID: "github.com/acme/project",
		Branches:   []RepoDeleteBranch{{Name: "main", Display: "main"}},
	}
	screen.phase = repoDeletePhaseScopePicker
	screen.selectedRepo = RepoDeleteOption{ArtifactID: "github.com/acme/project", Display: "acme/project"}
	screen.rebuildList()
	screen.choice = repoDeleteScopeBranch

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd != nil {
		t.Fatalf("did not expect command when choosing branch mode")
	}
	if screen.phase != repoDeletePhaseBranchPicker {
		t.Fatalf("phase = %v, want branch picker", screen.phase)
	}
}

// TestRepoDeleteScreen_ScopeRepoAdvancesToConfirm verifies whole-repo deletion requires an explicit scope choice first.
func TestRepoDeleteScreen_ScopeRepoAdvancesToConfirm(t *testing.T) {
	t.Parallel()
	screen := newRepoDeleteScreen(newStubServiceForTUI(t)).(*repoDeleteScreen)
	screen.preview = RepoDeletePreview{
		ArtifactID: "github.com/acme/project",
		Branches:   []RepoDeleteBranch{{Name: "main", Display: "main"}},
	}
	screen.phase = repoDeletePhaseScopePicker
	screen.selectedRepo = RepoDeleteOption{ArtifactID: "github.com/acme/project", Display: "acme/project"}
	screen.rebuildList()
	screen.list.Select(1)

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd != nil {
		t.Fatalf("did not expect command when choosing repo mode")
	}
	if screen.phase != repoDeletePhaseConfirm {
		t.Fatalf("phase = %v, want confirm", screen.phase)
	}
	if screen.selectedMode != repoDeleteScopeRepo {
		t.Fatalf("selectedMode = %q, want repo", screen.selectedMode)
	}
}

// TestRepoDeleteScreen_BranchSubmitAdvancesToConfirm verifies named branch selection advances to final confirmation.
func TestRepoDeleteScreen_BranchSubmitAdvancesToConfirm(t *testing.T) {
	t.Parallel()
	screen := newRepoDeleteScreen(newStubServiceForTUI(t)).(*repoDeleteScreen)
	screen.preview = RepoDeletePreview{
		ArtifactID: "github.com/acme/project",
		Branches: []RepoDeleteBranch{
			{Name: "main", Display: "main"},
		},
	}
	screen.phase = repoDeletePhaseBranchPicker
	screen.selectedRepo = RepoDeleteOption{ArtifactID: "github.com/acme/project", Display: "acme/project"}
	screen.rebuildList()

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd != nil {
		t.Fatalf("did not expect command on valid branch selection")
	}
	if screen.phase != repoDeletePhaseConfirm {
		t.Fatalf("phase = %v, want confirm", screen.phase)
	}
	if screen.selectedBranch.Name != "main" {
		t.Fatalf("selected branch = %#v, want main", screen.selectedBranch)
	}
}

// TestRepoDeleteScreen_ScopeBranchUnavailableForLegacyOnly verifies legacy-only repos can only be deleted as a whole repo.
func TestRepoDeleteScreen_ScopeBranchUnavailableForLegacyOnly(t *testing.T) {
	t.Parallel()
	screen := newRepoDeleteScreen(newStubServiceForTUI(t)).(*repoDeleteScreen)
	screen.preview = RepoDeletePreview{
		ArtifactID:          "github.com/charmbracelet/x",
		LegacyUnscopedCount: 1,
		Branches: []RepoDeleteBranch{
			{Name: "", Display: "(legacy unscoped artifact_ref)", LegacyUnscoped: true},
		},
	}
	rows := buildRepoDeleteScopeRows(screen.preview)
	if len(rows) != 2 {
		t.Fatalf("rows len = %d, want 2", len(rows))
	}
	if rows[0].selectable {
		t.Fatalf("expected branch delete row to be disabled for legacy-only repo")
	}
	if !strings.Contains(rows[0].label, "unavailable") {
		t.Fatalf("expected unavailable marker in %q", rows[0].label)
	}
}

// TestRepoDeleteScreen_ScopeBranchUnavailableForLegacyOnly_EnterShowsError verifies the disabled branch action cannot be entered.
func TestRepoDeleteScreen_ScopeBranchUnavailableForLegacyOnly_EnterShowsError(t *testing.T) {
	t.Parallel()
	screen := newRepoDeleteScreen(newStubServiceForTUI(t)).(*repoDeleteScreen)
	screen.preview = RepoDeletePreview{
		ArtifactID:          "github.com/charmbracelet/x",
		LegacyUnscopedCount: 1,
		Branches: []RepoDeleteBranch{
			{Name: "", Display: "(legacy unscoped artifact_ref)"},
		},
	}
	screen.phase = repoDeletePhaseScopePicker
	screen.selectedRepo = RepoDeleteOption{ArtifactID: "github.com/charmbracelet/x", Display: "charmbracelet/x"}
	screen.rebuildList()
	screen.list.Select(0)
	screen.choice = repoDeleteScopeBranch

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if screen.phase != repoDeletePhaseScopePicker {
		t.Fatalf("phase = %v, want scope picker", screen.phase)
	}
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok {
		t.Fatalf("msg = %T, want openModalMsg", msg)
	}
	if open.modal == nil || open.modal.id != "repo-delete-disabled-choice" {
		t.Fatalf("modal id = %v, want repo-delete-disabled-choice", open.modal)
	}
}

// TestRepoDeleteScreen_HandleBackFromBranchPickerReturnsScope verifies Esc from the branch picker returns to scope choice.
func TestRepoDeleteScreen_HandleBackFromBranchPickerReturnsScope(t *testing.T) {
	t.Parallel()
	screen := newRepoDeleteScreen(newStubServiceForTUI(t)).(*repoDeleteScreen)
	screen.phase = repoDeletePhaseBranchPicker
	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected branch-picker back action to be handled")
	}
	if cmd != nil {
		t.Fatalf("did not expect command when backing out of branch picker")
	}
	if screen.phase != repoDeletePhaseScopePicker {
		t.Fatalf("phase = %v, want scope picker", screen.phase)
	}
}

// TestRepoDeleteScreen_ConfirmCancelReturnsToBranchPicker verifies cancel from final confirm returns to the immediate previous step.
func TestRepoDeleteScreen_ConfirmCancelReturnsToBranchPicker(t *testing.T) {
	t.Parallel()
	screen := newRepoDeleteScreen(newStubServiceForTUI(t)).(*repoDeleteScreen)
	screen.phase = repoDeletePhaseConfirm
	screen.selectedMode = repoDeleteScopeBranch
	screen.action = repoDeleteConfirmCancel

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd != nil {
		t.Fatalf("did not expect work command when cancel is selected")
	}
	if screen.phase != repoDeletePhaseBranchPicker {
		t.Fatalf("phase = %v, want branch picker", screen.phase)
	}
}

// TestRepoDeleteScreen_ConfirmCancelRestoresRepoScopeChoice verifies repo-delete back navigation restores the previous scope choice.
func TestRepoDeleteScreen_ConfirmCancelRestoresRepoScopeChoice(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.repoDeleteOptionsFn = func() ([]RepoDeleteOption, error) {
		return []RepoDeleteOption{
			{ArtifactID: "github.com/acme/project", Display: "acme/project"},
			{ArtifactID: "github.com/charmbracelet/x", Display: "charmbracelet/x"},
		}, nil
	}
	screen := newRepoDeleteScreen(service).(*repoDeleteScreen)
	screen.selectedRepo = RepoDeleteOption{ArtifactID: "github.com/charmbracelet/x", Display: "charmbracelet/x"}
	screen.preview = RepoDeletePreview{
		ArtifactID: "github.com/charmbracelet/x",
		Branches:   []RepoDeleteBranch{{Name: "main", Display: "main"}},
	}
	screen.phase = repoDeletePhaseConfirm
	screen.selectedMode = repoDeleteScopeRepo
	screen.action = repoDeleteConfirmCancel

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd != nil {
		t.Fatalf("did not expect command when cancel is selected")
	}
	if screen.phase != repoDeletePhaseScopePicker {
		t.Fatalf("phase = %v, want scope picker", screen.phase)
	}
	if screen.choice != repoDeleteScopeRepo {
		t.Fatalf("choice = %q, want repo scope", screen.choice)
	}

	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected scope back action to be handled")
	}
	if cmd != nil {
		t.Fatalf("did not expect command when backing out to repo picker")
	}
	if screen.phase != repoDeletePhaseRepoPicker {
		t.Fatalf("phase = %v, want repo picker", screen.phase)
	}
	if screen.choice != "github.com/charmbracelet/x" {
		t.Fatalf("choice = %q, want github.com/charmbracelet/x", screen.choice)
	}
}

// TestRepoDeleteScreen_ConfirmCancelRestoresBranchChoice verifies branch-delete back navigation restores the previous branch choice.
func TestRepoDeleteScreen_ConfirmCancelRestoresBranchChoice(t *testing.T) {
	t.Parallel()
	screen := newRepoDeleteScreen(newStubServiceForTUI(t)).(*repoDeleteScreen)
	screen.preview = RepoDeletePreview{
		ArtifactID: "github.com/acme/project",
		Branches: []RepoDeleteBranch{
			{Name: "main", Display: "main"},
			{Name: "release/v1", Display: "release/v1"},
		},
	}
	screen.selectedRepo = RepoDeleteOption{ArtifactID: "github.com/acme/project", Display: "acme/project"}
	screen.selectedMode = repoDeleteScopeBranch
	screen.selectedBranch = RepoDeleteBranch{Name: "release/v1", Display: "release/v1"}
	screen.phase = repoDeletePhaseConfirm
	screen.action = repoDeleteConfirmCancel

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd != nil {
		t.Fatalf("did not expect command when cancel is selected")
	}
	if screen.phase != repoDeletePhaseBranchPicker {
		t.Fatalf("phase = %v, want branch picker", screen.phase)
	}
	if screen.choice != "release/v1" {
		t.Fatalf("choice = %q, want release/v1", screen.choice)
	}

	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected branch-picker back action to be handled")
	}
	if cmd != nil {
		t.Fatalf("did not expect command when backing out to scope picker")
	}
	if screen.phase != repoDeletePhaseScopePicker {
		t.Fatalf("phase = %v, want scope picker", screen.phase)
	}
	if screen.choice != repoDeleteScopeBranch {
		t.Fatalf("choice = %q, want branch scope", screen.choice)
	}
}

// TestRepoDeleteScreen_StartDeleteBranchPushesWork verifies branch deletion starts one work screen and calls the branch delete service method.
func TestRepoDeleteScreen_StartDeleteBranchPushesWork(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	deletedRepoID := ""
	deletedBranch := ""
	service.deleteRepoBranchFn = func(repoID string, branch string) error {
		deletedRepoID = repoID
		deletedBranch = branch
		return nil
	}
	repoScreen := newRepoDeleteScreen(service).(*repoDeleteScreen)
	repoScreen.selectedRepo = RepoDeleteOption{ArtifactID: "github.com/acme/project", Display: "acme/project"}
	repoScreen.selectedMode = repoDeleteScopeBranch
	repoScreen.selectedBranch = RepoDeleteBranch{Name: "main", Display: "main"}
	repoScreen.phase = repoDeletePhaseConfirm
	repoScreen.action = repoDeleteConfirmDelete

	next, cmd := repoScreen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if next != repoScreen {
		t.Fatalf("expected same screen instance")
	}
	msg := cmd()
	push, ok := msg.(pushScreenMsg)
	if !ok {
		t.Fatalf("msg = %T, want pushScreenMsg", msg)
	}
	work, ok := push.screen.(*workScreen)
	if !ok {
		t.Fatalf("pushed screen = %T, want *workScreen", push.screen)
	}
	followUp, err := work.work()
	if err != nil {
		t.Fatalf("work: %v", err)
	}
	if deletedRepoID != "github.com/acme/project" {
		t.Fatalf("deleted repo = %q, want github.com/acme/project", deletedRepoID)
	}
	if deletedBranch != "main" {
		t.Fatalf("deleted branch = %q, want main", deletedBranch)
	}
	if followUp == nil || followUp() == nil {
		t.Fatalf("expected sequence message from follow-up command")
	}
}

// TestRepoDeleteScreen_StartDeleteRepoPushesWork verifies whole-repo deletion still starts one work screen and calls the repo delete service method.
func TestRepoDeleteScreen_StartDeleteRepoPushesWork(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	deleted := ""
	service.deleteRepoFn = func(repoID string) error {
		deleted = repoID
		return nil
	}
	repoScreen := newRepoDeleteScreen(service).(*repoDeleteScreen)
	repoScreen.selectedRepo = RepoDeleteOption{ArtifactID: "github.com/acme/project", Display: "acme/project"}
	repoScreen.selectedMode = repoDeleteScopeRepo
	repoScreen.phase = repoDeletePhaseConfirm
	repoScreen.action = repoDeleteConfirmDelete

	next, cmd := repoScreen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if next != repoScreen {
		t.Fatalf("expected same screen instance")
	}
	msg := cmd()
	push, ok := msg.(pushScreenMsg)
	if !ok {
		t.Fatalf("msg = %T, want pushScreenMsg", msg)
	}
	work, ok := push.screen.(*workScreen)
	if !ok {
		t.Fatalf("pushed screen = %T, want *workScreen", push.screen)
	}
	followUp, err := work.work()
	if err != nil {
		t.Fatalf("work: %v", err)
	}
	if deleted != "github.com/acme/project" {
		t.Fatalf("deleted repo = %q, want github.com/acme/project", deleted)
	}
	if followUp == nil || followUp() == nil {
		t.Fatalf("expected sequence message from follow-up command")
	}
}

// TestRepoDeleteScreen_StartDeleteRepo_AuditFailureShowsDetails verifies audit leftovers surface a dedicated incomplete-delete modal.
func TestRepoDeleteScreen_StartDeleteRepo_AuditFailureShowsDetails(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.deleteRepoFn = func(repoID string) error {
		return &RepoDeleteAuditError{
			Report: RepoDeleteAuditReport{
				ArtifactID:     repoID,
				ScopeLabel:     repoID,
				RemainingCount: 2,
				AffectedChecks: []RepoDeleteAuditCheck{
					{Label: "code.Block", Count: 1},
					{Label: "ingest.Task", Count: 1},
				},
			},
		}
	}
	repoScreen := newRepoDeleteScreen(service).(*repoDeleteScreen)
	repoScreen.selectedRepo = RepoDeleteOption{ArtifactID: "github.com/acme/project", Display: "acme/project"}
	repoScreen.selectedMode = repoDeleteScopeRepo
	repoScreen.phase = repoDeletePhaseConfirm
	repoScreen.action = repoDeleteConfirmDelete

	_, cmd := repoScreen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	msg := cmd()
	push, ok := msg.(pushScreenMsg)
	if !ok {
		t.Fatalf("msg = %T, want pushScreenMsg", msg)
	}
	work, ok := push.screen.(*workScreen)
	if !ok {
		t.Fatalf("pushed screen = %T, want *workScreen", push.screen)
	}
	followUp, err := work.work()
	if err != nil {
		t.Fatalf("work: %v", err)
	}
	if followUp == nil {
		t.Fatalf("expected follow-up command for audit error")
	}
	batchMsg := unwrapFollowUpCmds(t, followUp())
	foundModal := false
	for _, entry := range batchMsg {
		msg := entry()
		open, ok := msg.(openModalMsg)
		if !ok {
			continue
		}
		foundModal = true
		if open.modal == nil || open.modal.id != "repo-delete-audit-error" {
			t.Fatalf("modal id = %v, want repo-delete-audit-error", open.modal)
		}
		body := strings.Join(open.modal.body, "\n")
		if !containsAll(body, "Remaining nodes: 2", "code.Block: 1", "ingest.Task: 1") {
			t.Fatalf("audit modal body = %q", body)
		}
	}
	if !foundModal {
		t.Fatalf("expected audit modal in follow-up sequence")
	}
}

// TestRepoDeleteScreen_StartDeleteBranch_AuditFailureShowsDetails verifies branch audit leftovers surface a dedicated incomplete-delete modal.
func TestRepoDeleteScreen_StartDeleteBranch_AuditFailureShowsDetails(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.deleteRepoBranchFn = func(repoID string, branch string) error {
		return &RepoDeleteAuditError{
			Report: RepoDeleteAuditReport{
				ArtifactID:     repoID,
				Branch:         branch,
				ScopeLabel:     repoID + "@" + branch,
				RemainingCount: 1,
				AffectedChecks: []RepoDeleteAuditCheck{
					{Label: "artifact.Metadata", Count: 1},
				},
			},
		}
	}
	repoScreen := newRepoDeleteScreen(service).(*repoDeleteScreen)
	repoScreen.selectedRepo = RepoDeleteOption{ArtifactID: "github.com/acme/project", Display: "acme/project"}
	repoScreen.selectedMode = repoDeleteScopeBranch
	repoScreen.selectedBranch = RepoDeleteBranch{Name: "main", Display: "main"}
	repoScreen.phase = repoDeletePhaseConfirm
	repoScreen.action = repoDeleteConfirmDelete

	_, cmd := repoScreen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	msg := cmd()
	push, ok := msg.(pushScreenMsg)
	if !ok {
		t.Fatalf("msg = %T, want pushScreenMsg", msg)
	}
	work, ok := push.screen.(*workScreen)
	if !ok {
		t.Fatalf("pushed screen = %T, want *workScreen", push.screen)
	}
	followUp, err := work.work()
	if err != nil {
		t.Fatalf("work: %v", err)
	}
	if followUp == nil {
		t.Fatalf("expected follow-up command for audit error")
	}
	batchMsg := unwrapFollowUpCmds(t, followUp())
	foundModal := false
	for _, entry := range batchMsg {
		msg := entry()
		open, ok := msg.(openModalMsg)
		if !ok {
			continue
		}
		foundModal = true
		if open.modal == nil || open.modal.id != "repo-delete-branch-audit-error" {
			t.Fatalf("modal id = %v, want repo-delete-branch-audit-error", open.modal)
		}
		body := strings.Join(open.modal.body, "\n")
		if !containsAll(body, "Remaining nodes: 1", "artifact.Metadata: 1") {
			t.Fatalf("audit modal body = %q", body)
		}
	}
	if !foundModal {
		t.Fatalf("expected audit modal in follow-up sequence")
	}
}

// TestRepoDeleteScreen_EmptySelectionOpensError verifies placeholder rows require a real selection.
func TestRepoDeleteScreen_EmptySelectionOpensError(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.repoDeleteOptionsFn = func() ([]RepoDeleteOption, error) { return nil, nil }
	screen := newRepoDeleteScreen(service).(*repoDeleteScreen)
	screen.choice = repoDeleteEmptyChoice

	cmd := screen.handleRepoSubmit()
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok {
		t.Fatalf("msg = %T, want openModalMsg", msg)
	}
	if open.modal == nil || open.modal.id != "repo-delete-empty" {
		t.Fatalf("modal id = %v, want repo-delete-empty", open.modal)
	}
}

// TestRepoDeleteScreen_ConfirmViewShowsLegacyRepoContext verifies repo delete confirm explains legacy unscoped cleanup.
func TestRepoDeleteScreen_ConfirmViewShowsLegacyRepoContext(t *testing.T) {
	t.Parallel()
	screen := newRepoDeleteScreen(newStubServiceForTUI(t)).(*repoDeleteScreen)
	screen.SetSize(100, 32)
	screen.phase = repoDeletePhaseConfirm
	screen.selectedRepo = RepoDeleteOption{ArtifactID: "github.com/charmbracelet/x", Display: "charmbracelet/x"}
	screen.selectedMode = repoDeleteScopeRepo
	screen.preview = RepoDeletePreview{
		ArtifactID:          "github.com/charmbracelet/x",
		LegacyUnscopedCount: 1,
		Branches: []RepoDeleteBranch{
			{Name: "", Display: "(legacy unscoped artifact_ref)", LegacyUnscoped: true},
		},
	}

	view := stripANSI(screen.View())
	if !containsAll(view, "legacy unscoped", "Delete permanently", "Legacy unscoped lineages also removed: 1") {
		t.Fatalf("expected legacy repo confirmation details in view, got %q", view)
	}
}

// TestRepoDeleteScreen_LoadOptionsErrorRendersMessage verifies picker load failures stay visible to the user.
func TestRepoDeleteScreen_LoadOptionsErrorRendersMessage(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.repoDeleteOptionsFn = func() ([]RepoDeleteOption, error) { return nil, context.DeadlineExceeded }
	screen := newRepoDeleteScreen(service).(*repoDeleteScreen)

	view := stripANSI(screen.View())
	if !containsAll(view, "Unable to load artifact list", context.DeadlineExceeded.Error()) {
		t.Fatalf("expected load error in view, got %q", view)
	}
}

// containsAll reports whether a string contains every fragment.
func containsAll(view string, fragments ...string) bool {
	for _, fragment := range fragments {
		if !strings.Contains(view, fragment) {
			return false
		}
	}
	return true
}

// unwrapFollowUpCmds extracts queued commands from Bubble Tea batch/sequence messages for deterministic tests.
func unwrapFollowUpCmds(t *testing.T, msg tea.Msg) []tea.Cmd {
	t.Helper()
	if batchMsg, ok := msg.(tea.BatchMsg); ok {
		return []tea.Cmd(batchMsg)
	}
	value := reflect.ValueOf(msg)
	if value.Kind() != reflect.Slice {
		t.Fatalf("follow-up msg = %T, want batch/sequence slice message", msg)
	}
	cmds := make([]tea.Cmd, 0, value.Len())
	for index := 0; index < value.Len(); index++ {
		cmd, ok := value.Index(index).Interface().(tea.Cmd)
		if !ok {
			t.Fatalf("follow-up entry %d = %T, want tea.Cmd", index, value.Index(index).Interface())
		}
		cmds = append(cmds, cmd)
	}
	return cmds
}
