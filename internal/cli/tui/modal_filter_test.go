// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"strings"
	"testing"

	tea "github.com/charmbracelet/bubbletea"
)

// TestFilterMenuModal_Select verifies filter-enabled menu modals emit selected values.
func TestFilterMenuModal_Select(t *testing.T) {
	t.Parallel()
	modal := newFilterMenuModal(
		"Prior repos",
		[]string{"Choose a repository."},
		[]modalOption{
			{Label: "acme/project", Value: "acme/project"},
			{Label: "zed/tooling", Value: "zed/tooling"},
		},
		"known-repo-picker",
	)
	if modal == nil {
		t.Fatalf("expected modal")
	}

	_, _ = modal.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("^ac")})
	if len(modal.filtered) != 1 {
		t.Fatalf("filtered len = %d, want 1", len(modal.filtered))
	}
	if modal.filtered[0].Value != "acme/project" {
		t.Fatalf("filtered value = %q, want %q", modal.filtered[0].Value, "acme/project")
	}

	_, cmd := modal.Update(tea.KeyMsg{Type: tea.KeyEnter})
	result := mustModalResultFromCmd(t, cmd)
	if !result.Confirmed {
		t.Fatalf("expected confirmed selection")
	}
	if result.Choice != "acme/project" {
		t.Fatalf("choice = %q, want %q", result.Choice, "acme/project")
	}
}

// TestFilterMenuModal_NoMatches verifies filter-enabled menus render empty-result feedback.
func TestFilterMenuModal_NoMatches(t *testing.T) {
	t.Parallel()
	modal := newFilterMenuModal(
		"Prior repos",
		[]string{"Choose a repository."},
		[]modalOption{
			{Label: "acme/project", Value: "acme/project"},
		},
		"known-repo-picker",
	)
	if modal == nil {
		t.Fatalf("expected modal")
	}

	_, _ = modal.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("nomatch")})
	if len(modal.filtered) != 0 {
		t.Fatalf("filtered len = %d, want 0", len(modal.filtered))
	}
	if !strings.Contains(modal.View(), "No matching options") {
		t.Fatalf("expected empty-result message in modal view")
	}
}

// TestFilterMenuModal_InputEditing verifies filter input editing keys refresh filtered rows.
func TestFilterMenuModal_InputEditing(t *testing.T) {
	t.Parallel()
	modal := newFilterMenuModal(
		"Prior repos",
		[]string{"Choose a repository."},
		[]modalOption{
			{Label: "acme/project", Value: "acme/project"},
			{Label: "zed/tooling", Value: "zed/tooling"},
		},
		"known-repo-picker",
	)
	if modal == nil {
		t.Fatalf("expected modal")
	}

	_, _ = modal.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("acme")})
	if len(modal.filtered) != 1 {
		t.Fatalf("filtered len after query = %d, want 1", len(modal.filtered))
	}
	_, _ = modal.Update(tea.KeyMsg{Type: tea.KeyBackspace})
	if len(modal.filtered) != 1 {
		t.Fatalf("filtered len after backspace = %d, want 1", len(modal.filtered))
	}
	_, _ = modal.Update(tea.KeyMsg{Type: tea.KeyCtrlU})
	if modal.filterQuery != "" {
		t.Fatalf("filter query = %q, want empty", modal.filterQuery)
	}
	if len(modal.filtered) != 2 {
		t.Fatalf("filtered len after clear = %d, want 2", len(modal.filtered))
	}
}

// TestModalOptionMatchesFilter verifies modal option matching honors fzf-like operators.
func TestModalOptionMatchesFilter(t *testing.T) {
	t.Parallel()
	option := modalOption{Label: "acme/tooling", Value: "acme/tooling"}
	tests := []struct {
		name  string
		query string
		want  bool
	}{
		{name: "exact contains", query: "' tool", want: true},
		{name: "prefix", query: "^acme", want: true},
		{name: "suffix leading dollar", query: "$tooling", want: true},
		{name: "suffix trailing dollar", query: "tooling$", want: true},
		{name: "fuzzy default", query: "ac/tg", want: true},
		{name: "no match", query: "^zed", want: false},
	}
	for _, testCase := range tests {
		if got := modalOptionMatchesFilter(option, testCase.query); got != testCase.want {
			t.Fatalf("%s: modalOptionMatchesFilter(%q) = %v, want %v", testCase.name, testCase.query, got, testCase.want)
		}
	}
}

// TestFilterMenuModal_Esc verifies filter-enabled menu modals support cancellation.
func TestFilterMenuModal_Esc(t *testing.T) {
	t.Parallel()
	modal := newFilterMenuModal(
		"Prior repos",
		[]string{"Choose a repository."},
		[]modalOption{{Label: "acme/project", Value: "acme/project"}},
		"known-repo-picker",
	)
	if modal == nil {
		t.Fatalf("expected modal")
	}
	_, cmd := modal.Update(tea.KeyMsg{Type: tea.KeyEsc})
	result := mustModalResultFromCmd(t, cmd)
	if result.Confirmed {
		t.Fatalf("expected esc to cancel")
	}
}

// TestFilterMenuModal_Navigation verifies arrow-key navigation still works while filtering is enabled.
func TestFilterMenuModal_Navigation(t *testing.T) {
	t.Parallel()
	modal := newFilterMenuModal(
		"Prior repos",
		[]string{"Choose a repository."},
		[]modalOption{
			{Label: "acme/project", Value: "acme/project"},
			{Label: "zed/tooling", Value: "zed/tooling"},
		},
		"known-repo-picker",
	)
	if modal == nil {
		t.Fatalf("expected modal")
	}
	_, _ = modal.Update(tea.KeyMsg{Type: tea.KeyDown})
	if modal.selection != 1 {
		t.Fatalf("selection = %d, want 1", modal.selection)
	}
	_, _ = modal.Update(tea.KeyMsg{Type: tea.KeyUp})
	if modal.selection != 0 {
		t.Fatalf("selection = %d, want 0", modal.selection)
	}
}

// TestConfirmModal_Keys verifies confirm/error modal key handling semantics.
func TestConfirmModal_Keys(t *testing.T) {
	t.Parallel()
	confirm := newConfirmModal("Exit?", []string{"Confirm exit."}, "Exit", "Cancel", "quit")
	if confirm == nil {
		t.Fatalf("expected confirm modal")
	}
	_, _ = confirm.Update(tea.KeyMsg{Type: tea.KeyRight})
	_, cmd := confirm.Update(tea.KeyMsg{Type: tea.KeyEnter})
	result := mustModalResultFromCmd(t, cmd)
	if result.Confirmed {
		t.Fatalf("expected right+enter to select cancel action")
	}

	_, cmd = confirm.Update(tea.KeyMsg{Type: tea.KeyEsc})
	result = mustModalResultFromCmd(t, cmd)
	if result.Confirmed {
		t.Fatalf("expected esc on confirm modal to cancel")
	}

	errorModal := newErrorModal("Done", []string{"Acknowledged."}, "done")
	if errorModal == nil {
		t.Fatalf("expected error modal")
	}
	_, cmd = errorModal.Update(tea.KeyMsg{Type: tea.KeyEsc})
	result = mustModalResultFromCmd(t, cmd)
	if !result.Confirmed {
		t.Fatalf("expected esc on error modal to confirm")
	}
}

// mustModalResultFromCmd resolves one modal command into its modalResult payload.
func mustModalResultFromCmd(t *testing.T, cmd tea.Cmd) modalResultMsg {
	t.Helper()
	if cmd == nil {
		t.Fatalf("expected non-nil command")
	}
	msg := cmd()
	result, ok := msg.(modalResultMsg)
	if !ok {
		t.Fatalf("expected modalResultMsg, got %T", msg)
	}
	return result
}
