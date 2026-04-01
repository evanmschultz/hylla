// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"errors"
	"strings"
	"testing"

	"github.com/charmbracelet/bubbles/list"
	tea "github.com/charmbracelet/bubbletea"
)

// TestUpdateScreen_PickerSpaceAndEnterAdvance verifies batch selection advances into confirmation.
func TestUpdateScreen_PickerSpaceAndEnterAdvance(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{TargetID: "github.com/acme/project@main", Display: "acme/project@main", Mode: "floating_branch", ActionClass: "structural_update", Reason: "structural update", Selectable: true},
			{TargetID: "github.com/acme/project@release", Display: "acme/project@release", Mode: "stable_release", ActionClass: "metadata_refresh", Reason: "metadata refresh", Selectable: true},
		}, nil
	}
	screen := newUpdateScreen(service).(*updateScreen)
	screen.SetSize(100, 32)
	loadUpdateScreenForTest(t, screen)

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeySpace})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if got := screen.selectedCount(); got != 1 {
		t.Fatalf("selected count after first toggle = %d, want 1", got)
	}
	_ = cmd
	_, _ = screen.Update(tea.KeyMsg{Type: tea.KeyDown})
	next, cmd = screen.Update(tea.KeyMsg{Type: tea.KeySpace})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if got := screen.selectedCount(); got != 2 {
		t.Fatalf("selected count after second toggle = %d, want 2", got)
	}
	_ = cmd

	next, cmd = screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd != nil {
		t.Fatalf("did not expect a follow-up command when entering confirmation")
	}
	if screen.phase != updatePhaseConfirm {
		t.Fatalf("phase = %v, want confirm", screen.phase)
	}
	if screen.action != updateConfirmRun {
		t.Fatalf("default confirm action = %v, want run", screen.action)
	}
	if got := screen.selectedCount(); got != 2 {
		t.Fatalf("selected count = %d, want 2", got)
	}
}

// TestUpdateScreen_CtrlATogglesAllActionable verifies ctrl+a selects and clears every actionable row.
func TestUpdateScreen_CtrlATogglesAllActionable(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{TargetID: "github.com/acme/project@main", Display: "acme/project@main", ActionClass: "structural_update", Selectable: true},
			{TargetID: "github.com/acme/project/release@main", Display: "acme/project/release@main", ActionClass: "metadata_refresh", Selectable: true},
			{TargetID: "github.com/acme/project@legacy", Display: "acme/project@legacy", ActionClass: "confirm_required", Selectable: false},
		}, nil
	}
	screen := newUpdateScreen(service).(*updateScreen)
	loadUpdateScreenForTest(t, screen)

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyCtrlA})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd != nil {
		t.Fatalf("did not expect follow-up command from ctrl+a")
	}
	if got := screen.selectedCount(); got != 2 {
		t.Fatalf("selected count after ctrl+a = %d, want 2", got)
	}
	if _, ok := screen.selected["github.com/acme/project@legacy"]; ok {
		t.Fatalf("expected unavailable row to remain unselected")
	}

	next, cmd = screen.Update(tea.KeyMsg{Type: tea.KeyCtrlA})
	if next != screen {
		t.Fatalf("expected same screen instance on second ctrl+a")
	}
	if cmd != nil {
		t.Fatalf("did not expect follow-up command from second ctrl+a")
	}
	if got := screen.selectedCount(); got != 0 {
		t.Fatalf("selected count after second ctrl+a = %d, want 0", got)
	}
}

// TestUpdateScreen_CtrlARespectsFilter verifies ctrl+a only selects actionable rows visible in the filtered list.
func TestUpdateScreen_CtrlARespectsFilter(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{TargetID: "github.com/acme/project@main", Display: "acme/project@main", ActionClass: "structural_update", Selectable: true},
			{TargetID: "github.com/acme/project/release@main", Display: "acme/project/release@main", ActionClass: "metadata_refresh", Selectable: true},
		}, nil
	}
	screen := newUpdateScreen(service).(*updateScreen)
	loadUpdateScreenForTest(t, screen)
	screen.selected = map[string]struct{}{"github.com/acme/project@main": {}}
	screen.list.SetFilterText("release")
	screen.list.SetFilterState(list.FilterApplied)

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyCtrlA})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd != nil {
		next, follow := screen.Update(cmd())
		if next != screen {
			t.Fatalf("expected same screen instance after follow-up command")
		}
		if follow != nil {
			t.Fatalf("did not expect nested follow-up command from filtered ctrl+a")
		}
	}
	if got := screen.selectedCount(); got != 1 {
		t.Fatalf("selected count after filtered ctrl+a = %d, want 1", got)
	}
	if _, ok := screen.selected["github.com/acme/project/release@main"]; !ok {
		t.Fatalf("expected visible filtered row to be selected")
	}
	if _, ok := screen.selected["github.com/acme/project@main"]; ok {
		t.Fatalf("expected hidden row to remain unselected")
	}
}

// TestUpdateScreen_CtrlAFilteredEmptyClearsHiddenSelection verifies ctrl+a clears stale hidden rows when the filtered view is empty.
func TestUpdateScreen_CtrlAFilteredEmptyClearsHiddenSelection(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{TargetID: "github.com/acme/project@main", Display: "acme/project@main", ActionClass: "structural_update", Selectable: true},
			{TargetID: "github.com/acme/project/release@main", Display: "acme/project/release@main", ActionClass: "metadata_refresh", Selectable: true},
		}, nil
	}
	screen := newUpdateScreen(service).(*updateScreen)
	loadUpdateScreenForTest(t, screen)
	screen.selected = map[string]struct{}{"github.com/acme/project@main": {}}
	screen.list.SetFilterText("qqqqqq")
	screen.list.SetFilterState(list.FilterApplied)

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyCtrlA})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd != nil {
		next, follow := screen.Update(cmd())
		if next != screen {
			t.Fatalf("expected same screen instance after follow-up command")
		}
		if follow != nil {
			t.Fatalf("did not expect nested follow-up command from empty filtered ctrl+a")
		}
	}
	if got := screen.selectedCount(); got != 0 {
		t.Fatalf("selected count after empty filtered ctrl+a = %d, want 0", got)
	}
}

// TestUpdateScreen_HandleBackFromConfirmReturnsPicker verifies Esc returns from confirmation to the picker.
func TestUpdateScreen_HandleBackFromConfirmReturnsPicker(t *testing.T) {
	t.Parallel()
	screen := newUpdateScreen(newStubServiceForTUI(t)).(*updateScreen)
	screen.phase = updatePhaseConfirm
	screen.action = updateConfirmRun
	screen.selected = map[string]struct{}{"github.com/acme/project@main": {}}

	cmd, handled := screen.HandleBack()
	if !handled {
		t.Fatalf("expected confirmation back action to be handled")
	}
	if cmd != nil {
		t.Fatalf("did not expect command when backing out of confirmation")
	}
	if screen.phase != updatePhasePicker {
		t.Fatalf("phase = %v, want picker", screen.phase)
	}
}

// TestUpdateScreen_ConfirmSubmitSelectsProcess verifies final confirmation routes into the spawned update process logs.
func TestUpdateScreen_ConfirmSubmitSelectsProcess(t *testing.T) {
	t.Parallel()
	var captured UpdateArtifactsRequest
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{TargetID: "github.com/acme/project@main", Display: "acme/project@main", Mode: "floating_branch", ActionClass: "structural_update", Reason: "structural update", Selectable: true},
		}, nil
	}
	service.startUpdateArtifactsFn = func(req UpdateArtifactsRequest) (*InspectInstance, error) {
		captured = req
		return &InspectInstance{ID: "inspect-update-1", Title: "Update github.com/acme/project@main", Status: "running"}, nil
	}
	screen := newUpdateScreen(service).(*updateScreen)
	loadUpdateScreenForTest(t, screen)
	screen.phase = updatePhaseConfirm
	screen.action = updateConfirmRun
	screen.selected = map[string]struct{}{"github.com/acme/project@main": {}}

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd == nil {
		t.Fatalf("expected process-selection command from submit")
	}
	msg := cmd()
	selectMsg, ok := msg.(selectWorkspaceProcessMsg)
	if !ok {
		t.Fatalf("msg = %T, want selectWorkspaceProcessMsg", msg)
	}
	if len(captured.TargetIDs) != 1 || captured.TargetIDs[0] != "github.com/acme/project@main" {
		t.Fatalf("captured request = %#v, want selected target id", captured)
	}
	if selectMsg.Kind != "ingest" {
		t.Fatalf("select kind = %q, want ingest", selectMsg.Kind)
	}
	if selectMsg.ID != "inspect-update-1" {
		t.Fatalf("select id = %q, want inspect-update-1", selectMsg.ID)
	}
}

// TestUpdateScreen_SourceChoiceEnterOpensModal verifies source-choice-required rows open the source modal before selection.
func TestUpdateScreen_SourceChoiceEnterOpensModal(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{
				TargetID:             "github.com/acme/project@main",
				Display:              "acme/project@main",
				ActionClass:          "confirm_required",
				Reason:               "local checkout is 1 commit ahead of the tracked remote target; choose local HEAD or stay on remote",
				SourceChoiceRequired: true,
				LocalSourceDir:       "/tmp/project",
				LocalCommit:          "abc1234",
				RemoteCommit:         "def5678",
			},
		}, nil
	}
	screen := newUpdateScreen(service).(*updateScreen)
	loadUpdateScreenForTest(t, screen)

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if cmd == nil {
		t.Fatalf("expected source-choice modal command")
	}
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok {
		t.Fatalf("expected openModalMsg, got %T", msg)
	}
	if open.modal == nil || open.modal.id != updateSourceModalID {
		t.Fatalf("modal id = %q, want %q", open.modal.id, updateSourceModalID)
	}
}

// TestUpdateScreen_SourceChoiceSelectionFlowsIntoStart verifies chosen source selections are forwarded into the update start request.
func TestUpdateScreen_SourceChoiceSelectionFlowsIntoStart(t *testing.T) {
	t.Parallel()
	var captured UpdateArtifactsRequest
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{
				TargetID:             "github.com/acme/project@main",
				Display:              "acme/project@main",
				ActionClass:          "confirm_required",
				Reason:               "local checkout is 1 commit ahead of the tracked remote target; choose local HEAD or stay on remote",
				SourceChoiceRequired: true,
				LocalSourceDir:       "/tmp/project",
				LocalCommit:          "abc1234",
				RemoteCommit:         "def5678",
			},
		}, nil
	}
	service.startUpdateArtifactsFn = func(req UpdateArtifactsRequest) (*InspectInstance, error) {
		captured = req
		return &InspectInstance{ID: "inspect-update-1", Title: "Update github.com/acme/project@main", Status: "running"}, nil
	}
	screen := newUpdateScreen(service).(*updateScreen)
	loadUpdateScreenForTest(t, screen)

	_, _ = screen.Update(modalResultMsg{ID: updateSourceModalID, Confirmed: true, Choice: updateSourceChoiceLocalValue})
	screen.selected = map[string]struct{}{"github.com/acme/project@main": {}}
	screen.phase = updatePhaseConfirm
	screen.action = updateConfirmRun

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if cmd == nil {
		t.Fatalf("expected process-selection command")
	}
	if got := captured.SourceChoices["github.com/acme/project@main"]; got != updateSourceChoiceLocalValue {
		t.Fatalf("captured source choice = %q, want local", got)
	}
}

// TestStartUpdateSelection_ErrorShowsModal verifies update startup failures surface a user-facing modal.
func TestStartUpdateSelection_ErrorShowsModal(t *testing.T) {
	t.Parallel()
	service := &stubService{
		startUpdateArtifactsFn: func(req UpdateArtifactsRequest) (*InspectInstance, error) {
			if len(req.TargetIDs) != 1 || req.TargetIDs[0] != "github.com/acme/project@main" {
				t.Fatalf("unexpected request: %#v", req)
			}
			return nil, errors.New("update launch failed")
		},
	}
	cmd := startUpdateSelection(service, UpdateArtifactsRequest{TargetIDs: []string{"github.com/acme/project@main"}})
	if cmd == nil {
		t.Fatalf("expected startup command")
	}
	msg := cmd()
	if _, ok := msg.(openModalMsg); !ok {
		t.Fatalf("expected openModalMsg, got %T", msg)
	}
}

// TestStartUpdateSelection_NilInstanceShowsModal verifies nil startup results are rejected.
func TestStartUpdateSelection_NilInstanceShowsModal(t *testing.T) {
	t.Parallel()
	service := &stubService{
		startUpdateArtifactsFn: func(req UpdateArtifactsRequest) (*InspectInstance, error) {
			if len(req.TargetIDs) != 1 || req.TargetIDs[0] != "github.com/acme/project@main" {
				t.Fatalf("unexpected request: %#v", req)
			}
			return nil, nil
		},
	}
	cmd := startUpdateSelection(service, UpdateArtifactsRequest{TargetIDs: []string{"github.com/acme/project@main"}})
	if cmd == nil {
		t.Fatalf("expected startup command")
	}
	msg := cmd()
	if _, ok := msg.(openModalMsg); !ok {
		t.Fatalf("expected openModalMsg, got %T", msg)
	}
}

// TestUpdateScreen_PolicyKeyOpensModal verifies pressing p opens the in-screen update-policy chooser.
func TestUpdateScreen_PolicyKeyOpensModal(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{TargetID: "github.com/acme/project@main", Display: "acme/project@main", ActionClass: "confirm_required", Reason: "legacy lineage needs an explicit update policy", Selectable: false, PolicyArtifactRef: "github.com/acme/project@main"},
		}, nil
	}
	screen := newUpdateScreen(service).(*updateScreen)
	screen.SetSize(100, 32)
	loadUpdateScreenForTest(t, screen)

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune{'p'}})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd == nil {
		t.Fatalf("expected modal command from policy key")
	}
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok {
		t.Fatalf("msg = %T, want openModalMsg", msg)
	}
	if open.modal == nil {
		t.Fatalf("expected modal payload")
	}
	if open.modal.id != updatePolicyModalID {
		t.Fatalf("modal id = %q, want %q", open.modal.id, updatePolicyModalID)
	}
	if len(open.modal.options) != 3 {
		t.Fatalf("len(modal options) = %d, want 3", len(open.modal.options))
	}
	if screen.policyRef != "github.com/acme/project@main" {
		t.Fatalf("policyRef = %q, want selected artifact ref", screen.policyRef)
	}
}

// TestUpdateScreen_PolicyModalSubmitStartsWork verifies policy selection launches work that persists the choice.
func TestUpdateScreen_PolicyModalSubmitStartsWork(t *testing.T) {
	t.Parallel()
	var captured UpdatePolicyRequest
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{TargetID: "github.com/acme/project@main", Display: "acme/project@main", ActionClass: "confirm_required", Reason: "legacy lineage needs an explicit update policy", Selectable: false, PolicyArtifactRef: "github.com/acme/project@main"},
		}, nil
	}
	service.setUpdatePolicyFn = func(req UpdatePolicyRequest) error {
		captured = req
		return nil
	}
	screen := newUpdateScreen(service).(*updateScreen)
	loadUpdateScreenForTest(t, screen)

	_, modalCmd := screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune{'p'}})
	if modalCmd == nil {
		t.Fatalf("expected modal command from policy key")
	}
	_ = modalCmd()

	next, cmd := screen.Update(modalResultMsg{ID: updatePolicyModalID, Confirmed: true, Choice: updatePolicyChoicePinned})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd == nil {
		t.Fatalf("expected work-screen command from policy submit")
	}
	msg := cmd()
	push, ok := msg.(pushScreenMsg)
	if !ok {
		t.Fatalf("msg = %T, want pushScreenMsg", msg)
	}
	work, ok := push.screen.(*workScreen)
	if !ok {
		t.Fatalf("expected work screen, got %T", push.screen)
	}
	nextCmd, err := work.work()
	if err != nil {
		t.Fatalf("work: %v", err)
	}
	if captured.ArtifactRef != "github.com/acme/project@main" {
		t.Fatalf("captured artifact ref = %q, want selected artifact ref", captured.ArtifactRef)
	}
	if captured.Mode != updatePolicyChoicePinned {
		t.Fatalf("captured mode = %q, want pinned", captured.Mode)
	}
	if nextCmd == nil {
		t.Fatalf("expected success follow-up command")
	}
}

// TestUpdatePolicyModalBody_BlockedSummary verifies blocked rows show concise modal copy instead of raw planner output.
func TestUpdatePolicyModalBody_BlockedSummary(t *testing.T) {
	t.Parallel()
	body := updatePolicyModalBody(UpdateArtifactOption{
		TargetID:    "github.com/acme/project@main",
		Display:     "acme/project@main",
		ActionClass: "blocked",
		Reason:      "git merge-base --is-ancestor abc123 def456 exited with status 1",
		Selectable:  false,
	})
	if len(body) < 2 {
		t.Fatalf("expected modal body lines, got %#v", body)
	}
	if strings.Contains(strings.Join(body, "\n"), "git merge-base") {
		t.Fatalf("expected blocked modal copy to hide raw planner output, got %#v", body)
	}
	if !strings.Contains(strings.Join(body, "\n"), "blocked update plan") {
		t.Fatalf("expected blocked summary copy, got %#v", body)
	}
}

// TestUpdatePolicyModalBody_GroupedTargetIncludesEditableLineage verifies grouped targets identify the lineage that will be edited.
func TestUpdatePolicyModalBody_GroupedTargetIncludesEditableLineage(t *testing.T) {
	t.Parallel()
	body := updatePolicyModalBody(UpdateArtifactOption{
		TargetID:          "github.com/acme/project@main",
		Display:           "acme/project@main",
		ActionClass:       "confirm_required",
		Reason:            "1 lineage needs explicit update policy",
		LineageCount:      2,
		PolicyArtifactRef: "github.com/acme/project/module@main",
	})
	joined := strings.Join(body, "\n")
	if !strings.Contains(joined, "Editable lineage: github.com/acme/project/module@main") {
		t.Fatalf("expected editable lineage callout, got %#v", body)
	}
}

// TestUpdateUnavailableSummary_BlockedSummary verifies the generic unavailable modal also hides raw planner output.
func TestUpdateUnavailableSummary_BlockedSummary(t *testing.T) {
	t.Parallel()
	summary := updateUnavailableSummary(UpdateArtifactOption{
		ActionClass: "blocked",
		Reason:      "git merge-base --is-ancestor abc123 def456 exited with status 1",
		Selectable:  false,
	})
	if strings.Contains(summary, "git merge-base") {
		t.Fatalf("expected blocked unavailable summary to hide raw planner output, got %q", summary)
	}
	if !strings.Contains(summary, "blocked update plan") {
		t.Fatalf("expected blocked summary copy, got %q", summary)
	}
}

// TestUpdatePolicySelectionIndex_PrefersEditableLineageMode verifies grouped policy editing defaults to the editable lineage mode.
func TestUpdatePolicySelectionIndex_PrefersEditableLineageMode(t *testing.T) {
	t.Parallel()
	index := updatePolicySelectionIndex(UpdateArtifactOption{
		Mode:       "mixed",
		PolicyMode: updatePolicyChoicePinned,
	})
	if index != 2 {
		t.Fatalf("selection index = %d, want pinned index", index)
	}
}

// TestUpdatePolicySelectionIndex_ConfirmRequiredDefaultsToBranchHead verifies legacy branch rows do not default back to stable-release tracking.
func TestUpdatePolicySelectionIndex_ConfirmRequiredDefaultsToBranchHead(t *testing.T) {
	t.Parallel()
	index := updatePolicySelectionIndex(UpdateArtifactOption{
		ActionClass: "confirm_required",
		Branch:      "main",
	})
	if index != 1 {
		t.Fatalf("selection index = %d, want floating-branch index", index)
	}
}

// TestUpdateScreen_PolicyKeyAmbiguousShowsLineageRefs verifies ambiguous grouped rows expose concrete lineage refs for CLI follow-up.
func TestUpdateScreen_PolicyKeyAmbiguousShowsLineageRefs(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{
				TargetID:    "github.com/acme/project@main",
				Display:     "acme/project@main",
				ActionClass: "confirm_required",
				Reason:      "2 lineages need explicit update policy",
				Selectable:  false,
				LineageRefs: []string{
					"github.com/acme/project@main",
					"github.com/acme/project/module@main",
				},
			},
		}, nil
	}
	screen := newUpdateScreen(service).(*updateScreen)
	loadUpdateScreenForTest(t, screen)

	next, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune{'p'}})
	if next != screen {
		t.Fatalf("expected same screen instance")
	}
	if cmd == nil {
		t.Fatalf("expected modal command from policy key")
	}
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok {
		t.Fatalf("msg = %T, want openModalMsg", msg)
	}
	body := strings.Join(open.modal.body, "\n")
	if !strings.Contains(body, "github.com/acme/project/module@main") {
		t.Fatalf("expected ambiguous modal to include lineage refs, got %#v", open.modal.body)
	}
}

// loadUpdateScreenForTest executes the async load command synchronously for deterministic tests.
func loadUpdateScreenForTest(t *testing.T, screen *updateScreen) {
	t.Helper()
	if screen == nil {
		t.Fatalf("screen is nil")
	}
	cmd := screen.Init()
	if cmd == nil {
		t.Fatalf("expected init command for update screen loading")
	}
	msg := cmd()
	next, follow := screen.Update(msg)
	loaded, ok := next.(*updateScreen)
	if !ok || loaded == nil {
		t.Fatalf("loaded screen = %T, want *updateScreen", next)
	}
	*screen = *loaded
	if follow != nil {
		t.Fatalf("did not expect follow-up command after loading options")
	}
	if screen.loading {
		t.Fatalf("screen still marked loading after init command")
	}
}
