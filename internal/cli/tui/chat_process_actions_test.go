// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"
	"strings"
	"testing"

	tea "github.com/charmbracelet/bubbletea"
)

// TestProcessRowActionForKindStatus_ClassifiesTerminalStates verifies stop vs dismiss selection by process status.
func TestProcessRowActionForKindStatus_ClassifiesTerminalStates(t *testing.T) {
	t.Parallel()
	testCases := []struct {
		name   string
		kind   string
		status string
		want   processRowAction
	}{
		{name: "mcp running stops", kind: "mcp", status: "running", want: processRowActionStop},
		{name: "mcp stopped dismisses", kind: "mcp", status: "stopped", want: processRowActionDismiss},
		{name: "mcp error dismisses", kind: "mcp", status: "error", want: processRowActionDismiss},
		{name: "ingest running stops", kind: "ingest", status: "running", want: processRowActionStop},
		{name: "ingest stopping still stops", kind: "ingest", status: "stopping", want: processRowActionStop},
		{name: "ingest completed dismisses", kind: "ingest", status: "completed", want: processRowActionDismiss},
		{name: "ingest stopped dismisses", kind: "ingest", status: "stopped", want: processRowActionDismiss},
		{name: "ingest error dismisses", kind: "ingest", status: "error", want: processRowActionDismiss},
		{name: "unknown kind has no action", kind: "none", status: "running", want: processRowActionNone},
	}
	for _, tc := range testCases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if got := processRowActionForKindStatus(tc.kind, tc.status); got != tc.want {
				t.Fatalf("action = %q, want %q", got, tc.want)
			}
		})
	}
}

// TestChatScreen_ManageProcessesModal_LabelsByRowAction verifies stop vs dismiss labels in the process manager.
func TestChatScreen_ManageProcessesModal_LabelsByRowAction(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{{
		ID:     "mcp-01",
		Status: "running",
		Logs:   &stubLogBuffer{content: "mcp logs"},
	}}
	service.inspectInstances = []InspectInstance{{
		ID:     "inspect-01",
		Status: "completed",
		Logs:   &stubLogBuffer{content: "ingest logs"},
	}}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.syncProcessList()
	modal := screen.newManageProcessesModal()
	if modal == nil {
		t.Fatalf("expected manage processes modal")
	}
	values := map[string]string{}
	for _, option := range modal.options {
		values[strings.TrimSpace(option.Value)] = strings.TrimSpace(option.Label)
	}
	stopValue := "manage:proc:stop:mcp:mcp-01"
	if got := values[stopValue]; !strings.HasPrefix(got, "Stop process:") {
		t.Fatalf("label for %q = %q, want Stop process prefix", stopValue, got)
	}
	dismissValue := "manage:proc:dismiss:ingest:inspect-01"
	if got := values[dismissValue]; !strings.HasPrefix(got, "Dismiss process:") {
		t.Fatalf("label for %q = %q, want Dismiss process prefix", dismissValue, got)
	}
}

// TestChatScreen_Update_KeyX_ContextSensitiveAction verifies `x` stops active rows and dismisses terminal rows.
func TestChatScreen_Update_KeyX_ContextSensitiveAction(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{{
		ID:     "mcp-01",
		Status: "running",
		Logs:   &stubLogBuffer{content: "mcp logs"},
	}}
	service.inspectInstances = []InspectInstance{{
		ID:     "inspect-01",
		Status: "completed",
		Logs:   &stubLogBuffer{content: "ingest logs"},
	}}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.setFocus(chatFocusProcesses)
	screen.syncProcessList()

	screen.procList.Select(0)
	screen.syncActiveProcessFromList()
	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("x")})
	open := mustOpenModalFromCmd(t, cmd)
	if got := strings.TrimSpace(open.modal.id); got != "confirm:proc:stop:mcp:mcp-01" {
		t.Fatalf("modal id = %q, want %q", got, "confirm:proc:stop:mcp:mcp-01")
	}

	screen.procList.Select(1)
	screen.syncActiveProcessFromList()
	_, cmd = screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("x")})
	open = mustOpenModalFromCmd(t, cmd)
	if got := strings.TrimSpace(open.modal.id); got != "confirm:proc:dismiss:ingest:inspect-01" {
		t.Fatalf("modal id = %q, want %q", got, "confirm:proc:dismiss:ingest:inspect-01")
	}
}

// TestChatScreen_HandleManageChoice_ProcessDismissConfirm verifies dismiss actions open a dismiss confirmation modal.
func TestChatScreen_HandleManageChoice_ProcessDismissConfirm(t *testing.T) {
	t.Parallel()
	screen := newChatScreen(newStubServiceForTUI(t), newChatStore()).(*chatScreen)
	cmd := screen.handleManageChoice("manage:proc:dismiss:ingest:inspect-01")
	open := mustOpenModalFromCmd(t, cmd)
	if got := strings.TrimSpace(open.modal.id); got != "confirm:proc:dismiss:ingest:inspect-01" {
		t.Fatalf("modal id = %q, want %q", got, "confirm:proc:dismiss:ingest:inspect-01")
	}
	if got := strings.TrimSpace(open.modal.title); got != "Dismiss process?" {
		t.Fatalf("modal title = %q, want %q", got, "Dismiss process?")
	}
}

// TestChatScreen_HandleModalResult_ConfirmProcDismiss verifies dismiss confirmations dispatch to dismiss service methods.
func TestChatScreen_HandleModalResult_ConfirmProcDismiss(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.inspectInstances = []InspectInstance{{
		ID:     "inspect-01",
		Status: "completed",
		Logs:   &stubLogBuffer{content: "ingest logs"},
	}}
	called := 0
	service.dismissInspectFn = func(id string) error {
		if id != "inspect-01" {
			return fmt.Errorf("unexpected dismiss id: %s", id)
		}
		called++
		return nil
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.syncProcessList()
	cmd := screen.handleModalResult(modalResultMsg{ID: "confirm:proc:dismiss:ingest:inspect-01", Confirmed: true})
	if cmd != nil {
		msg := cmd()
		if _, ok := msg.(openModalMsg); ok {
			t.Fatalf("expected dismiss success without error modal")
		}
	}
	if called != 1 {
		t.Fatalf("dismiss call count = %d, want 1", called)
	}
}

// TestChatScreen_HandleManageChoice_ProcessDismissConfirm_ColonID verifies manage parsing preserves IDs containing colons.
func TestChatScreen_HandleManageChoice_ProcessDismissConfirm_ColonID(t *testing.T) {
	t.Parallel()
	screen := newChatScreen(newStubServiceForTUI(t), newChatStore()).(*chatScreen)
	cmd := screen.handleManageChoice("manage:proc:dismiss:ingest:scc:inspect:01")
	open := mustOpenModalFromCmd(t, cmd)
	if got := strings.TrimSpace(open.modal.id); got != "confirm:proc:dismiss:ingest:scc:inspect:01" {
		t.Fatalf("modal id = %q, want %q", got, "confirm:proc:dismiss:ingest:scc:inspect:01")
	}
}

// TestChatScreen_HandleModalResult_ConfirmProcDismiss_ColonID verifies confirm payload parsing preserves IDs containing colons.
func TestChatScreen_HandleModalResult_ConfirmProcDismiss_ColonID(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.inspectInstances = []InspectInstance{{
		ID:     "scc:inspect:01",
		Status: "completed",
		Logs:   &stubLogBuffer{content: "ingest logs"},
	}}
	called := 0
	service.dismissInspectFn = func(id string) error {
		if id != "scc:inspect:01" {
			return fmt.Errorf("unexpected dismiss id: %s", id)
		}
		called++
		return nil
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.syncProcessList()
	cmd := screen.handleModalResult(modalResultMsg{ID: "confirm:proc:dismiss:ingest:scc:inspect:01", Confirmed: true})
	if cmd == nil {
		t.Fatalf("expected async dismiss command")
	}
	msg := cmd()
	if _, ok := msg.(processActionResultMsg); !ok {
		t.Fatalf("expected processActionResultMsg, got %T", msg)
	}
	if called != 1 {
		t.Fatalf("dismiss call count = %d, want 1", called)
	}
}

// TestChatScreen_ProcessActionResult_StopErrorModal verifies stop failures surface a modal from async action results.
func TestChatScreen_ProcessActionResult_StopErrorModal(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.stopInspectFn = func(string) error {
		return fmt.Errorf("stop failed")
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	cmd := screen.stopProcess("ingest", "inspect-01")
	if cmd == nil {
		t.Fatalf("expected async stop command")
	}
	msg := cmd()
	result, ok := msg.(processActionResultMsg)
	if !ok {
		t.Fatalf("expected processActionResultMsg, got %T", msg)
	}
	if result.Err == nil {
		t.Fatalf("expected stop error result")
	}
	_, follow := screen.Update(result)
	open := mustOpenModalFromCmd(t, follow)
	if got := strings.TrimSpace(open.modal.title); got != "Stop failed" {
		t.Fatalf("modal title = %q, want %q", got, "Stop failed")
	}
}

// TestChatScreen_ProcessActionResult_DismissMCPErrorModal verifies dismiss failures surface a modal from async action results.
func TestChatScreen_ProcessActionResult_DismissMCPErrorModal(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.dismissMCPFn = func(string) error {
		return fmt.Errorf("dismiss failed")
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	cmd := screen.dismissProcess("mcp", "mcp-01")
	if cmd == nil {
		t.Fatalf("expected async dismiss command")
	}
	msg := cmd()
	result, ok := msg.(processActionResultMsg)
	if !ok {
		t.Fatalf("expected processActionResultMsg, got %T", msg)
	}
	if result.Err == nil {
		t.Fatalf("expected dismiss error result")
	}
	_, follow := screen.Update(result)
	open := mustOpenModalFromCmd(t, follow)
	if got := strings.TrimSpace(open.modal.title); got != "Dismiss failed" {
		t.Fatalf("modal title = %q, want %q", got, "Dismiss failed")
	}
}

// mustOpenModalFromCmd unwraps an open-modal command message for assertions.
func mustOpenModalFromCmd(t *testing.T, cmd tea.Cmd) openModalMsg {
	t.Helper()
	if cmd == nil {
		t.Fatalf("expected non-nil modal command")
	}
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok {
		t.Fatalf("expected openModalMsg, got %T", msg)
	}
	if open.modal == nil {
		t.Fatalf("expected modal payload")
	}
	return open
}
