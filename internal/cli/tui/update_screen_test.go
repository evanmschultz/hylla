// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"strings"
	"testing"

	tea "github.com/charmbracelet/bubbletea"
)

// TestUpdateScreen_PickerSpaceAndEnterAdvance verifies batch selection advances into confirmation.
func TestUpdateScreen_PickerSpaceAndEnterAdvance(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{ArtifactRef: "github.com/acme/project@main", Display: "acme/project@main", Mode: "floating_branch", ActionClass: "structural_update", Reason: "structural update", Selectable: true},
			{ArtifactRef: "github.com/acme/project@release", Display: "acme/project@release", Mode: "stable_release", ActionClass: "metadata_refresh", Reason: "metadata refresh", Selectable: true},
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

// TestUpdateScreen_ConfirmSubmitStartsWork verifies final confirmation launches the update work screen.
func TestUpdateScreen_ConfirmSubmitStartsWork(t *testing.T) {
	t.Parallel()
	var captured UpdateArtifactsRequest
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{ArtifactRef: "github.com/acme/project@main", Display: "acme/project@main", Mode: "floating_branch", ActionClass: "structural_update", Reason: "structural update", Selectable: true},
		}, nil
	}
	service.updateArtifactsFn = func(req UpdateArtifactsRequest) error {
		captured = req
		return nil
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
		t.Fatalf("expected work-screen command from submit")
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
	if len(captured.ArtifactRefs) != 1 || captured.ArtifactRefs[0] != "github.com/acme/project@main" {
		t.Fatalf("captured request = %#v, want selected artifact ref", captured)
	}
	if nextCmd == nil {
		t.Fatalf("expected success follow-up command")
	}
}

// TestUpdateScreen_PolicyKeyOpensModal verifies pressing p opens the in-screen update-policy chooser.
func TestUpdateScreen_PolicyKeyOpensModal(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{ArtifactRef: "github.com/acme/project@main", Display: "acme/project@main", ActionClass: "confirm_required", Reason: "legacy lineage needs an explicit update policy", Selectable: false},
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
			{ArtifactRef: "github.com/acme/project@main", Display: "acme/project@main", ActionClass: "confirm_required", Reason: "legacy lineage needs an explicit update policy", Selectable: false},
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
		ArtifactRef: "github.com/acme/project@main",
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
