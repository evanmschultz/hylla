// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"strings"
	"testing"
	"time"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"
	"github.com/charmbracelet/lipgloss"
)

// TestInspectVersionScreen_CustomAndConfirm covers custom ref and confirm flows.
func TestInspectVersionScreen_CustomAndConfirm(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	info := RepoVersionOptions{Versioned: true, LatestRelease: "v0.1.0", LatestSemver: "v0.1.0"}
	screen := newInspectVersionScreen(service, InspectPlan{SourceURL: "https://github.com/org/repo.git"}, info, "v0.1.0", true).(*inspectVersionScreen)

	screen.step = inspectVersionCustomRef
	screen.buildForm()
	screen.customRef = "main"
	screen.form.State = huh.StateCompleted
	screen.Update(nil)

	screen.step = inspectVersionConfirm
	screen.useLatest = true
	screen.buildForm()
	screen.form.State = huh.StateCompleted
	screen.Update(nil)

	screen.resetForm()
}

// TestHandleGitHubPlan_Workflow exercises version resolution work functions.
func TestHandleGitHubPlan_Workflow(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.resolveVersionFn = func(_, runID, _ string) (RepoVersionOptions, error) {
		return RepoVersionOptions{RunID: runID, LatestRelease: "v0.1.0", LatestSemver: "v0.1.0", Versioned: true}, nil
	}
	screen := newInspectScreen(service).(*inspectScreen)
	cmd := screen.handleGitHubPlan(InspectPlan{SourceURL: "https://github.com/org/repo.git", RunID: "run-1"})
	if cmd == nil {
		t.Fatalf("expected command")
	}
	msg := cmd()
	push, ok := msg.(pushScreenMsg)
	if !ok {
		t.Fatalf("expected push screen msg")
	}
	work, ok := push.screen.(*workScreen)
	if !ok {
		t.Fatalf("expected work screen")
	}
	workCmd := work.Init()
	if workCmd == nil {
		t.Fatalf("expected work cmd")
	}
	workMsg := workCmd()
	work.Update(workMsg)
}

// TestKeyMatchers verifies back and quit key helpers.
func TestKeyMatchers(t *testing.T) {
	t.Parallel()
	if !matchesBackKey(tea.KeyMsg{Type: tea.KeyEsc}) {
		t.Fatalf("expected back key match")
	}
	if !matchesQuitKey(tea.KeyMsg{Type: tea.KeyCtrlC}) {
		t.Fatalf("expected quit key match")
	}
}

// TestRequestedRefFromPlan covers requested ref selection helper.
func TestRequestedRefFromPlan(t *testing.T) {
	t.Parallel()
	ref, isVersion := requestedRefFromPlan(InspectPlan{Ref: "main"})
	if ref != "main" || isVersion {
		t.Fatalf("expected ref main")
	}
	ref, isVersion = requestedRefFromPlan(InspectPlan{Version: "v0.1.0"})
	if ref != "v0.1.0" || !isVersion {
		t.Fatalf("expected version v0.1.0")
	}
}

// TestChatStore_SetActive verifies chat store selection updates.
func TestChatStore_SetActive(t *testing.T) {
	t.Parallel()
	store := newChatStore()
	store.add(&chatSession{ID: "chat-01"})
	store.add(&chatSession{ID: "chat-02"})
	store.setActive(0)
	if store.activeSession().ID != "chat-01" {
		t.Fatalf("expected chat-01 active")
	}
	store.setActive(1)
	if store.activeSession().ID != "chat-02" {
		t.Fatalf("expected chat-02 active")
	}
}

// TestChatSetupScreen_View verifies view rendering for setup screens.
func TestChatSetupScreen_View(t *testing.T) {
	t.Parallel()
	screen := newChatSetup(newStubServiceForTUI(t), newChatStore(), chatKindGettingStarted, "guide").(*chatSetupScreen)
	if screen.View() == "" {
		t.Fatalf("expected view output")
	}
}

// TestChatScreen_Help verifies chat help output is populated.
func TestChatScreen_Help(t *testing.T) {
	t.Parallel()
	screen := newChatScreen(newStubServiceForTUI(t), newChatStore()).(*chatScreen)
	if screen.Help() == "" {
		t.Fatalf("expected help output")
	}
}

// TestChatScreen_ShortcutsComposerExcludesManage verifies composer shortcuts do not advertise manage/kill.
func TestChatScreen_ShortcutsComposerExcludesManage(t *testing.T) {
	t.Parallel()
	screen := newChatScreen(newStubServiceForTUI(t), newChatStore()).(*chatScreen)
	modal := newShortcutModal(screen)
	if modal == nil {
		t.Fatalf("expected shortcuts modal")
	}
	body := strings.Join(modal.body, "\n")
	if strings.Count(body, "- m: manage") != 2 {
		t.Fatalf("expected manage shortcut in sidebar/conversation only")
	}
	if strings.Count(body, "- x: close/stop") != 2 {
		t.Fatalf("expected close/stop shortcut in sidebar/conversation only")
	}
}

// TestChatScreen_ShortcutsProcessLogsContext verifies shortcut help reflects process logs rendering.
func TestChatScreen_ShortcutsProcessLogsContext(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{{ID: "mcp-01", Status: "running", Logs: &stubLogBuffer{content: "logs"}}}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("mcp", "mcp-01")
	modal := newShortcutModal(screen)
	if modal == nil {
		t.Fatalf("expected shortcuts modal")
	}
	body := strings.Join(modal.body, "\n")
	if !strings.Contains(body, "Process logs") {
		t.Fatalf("expected process logs section in shortcuts")
	}
	if strings.Contains(body, "Composer") {
		t.Fatalf("did not expect composer section while logs are rendered")
	}
}

// TestChatScreen_ProcessSelectionLoadsSnapshotWithoutChangeSignal verifies selecting a different process reloads buffered logs even without a change event.
func TestChatScreen_ProcessSelectionLoadsSnapshotWithoutChangeSignal(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{
			ID:     "mcp-01",
			Status: "running",
			Logs: &stubLogBuffer{
				content: "2026-02-27T15:12:58-07:00 INFO mcp-01: first",
			},
		},
		{
			ID:     "mcp-02",
			Status: "running",
			Logs: &stubLogBuffer{
				content: "2026-02-27T15:12:59-07:00 WARN mcp-02: second",
			},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()

	screen.selectProcess("mcp", "mcp-01")
	if !strings.Contains(screen.filteredProcessLogText, "mcp-01: first") {
		t.Fatalf("expected first process logs, got %q", screen.filteredProcessLogText)
	}

	screen.selectProcess("mcp", "mcp-02")
	if !strings.Contains(screen.filteredProcessLogText, "mcp-02: second") {
		t.Fatalf("expected second process logs, got %q", screen.filteredProcessLogText)
	}
	if strings.Contains(screen.filteredProcessLogText, "mcp-01: first") {
		t.Fatalf("expected previous process logs to be replaced, got %q", screen.filteredProcessLogText)
	}
}

// TestChatScreen_ProcessLogsHeaderUsesSelectedTitle verifies the log pane header uses the selected process title instead of a generic id.
func TestChatScreen_ProcessLogsHeaderUsesSelectedTitle(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.inspectInstances = []InspectInstance{
		{
			ID:     "inspect-batch-1",
			Title:  "Batch ingest charmbracelet/x (0/19 finished, 0 failed, 0 stopped, 19 running)",
			Status: "running",
			Logs:   &stubLogBuffer{content: "batch logs"},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("ingest", "inspect-batch-1")

	view := screen.renderProcessLogs()
	if !strings.Contains(view, "Batch ingest charmbracelet/x") {
		t.Fatalf("expected batch title in process log header, got %q", view)
	}
	if strings.Contains(view, "inspect-batch-1 (ingest)") {
		t.Fatalf("expected generic process id header to be replaced, got %q", view)
	}
}

// TestChatScreen_ProcessLogsFilterInput verifies logs mode renders and applies in-memory filter input.
func TestChatScreen_ProcessLogsFilterInput(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{
			ID:     "mcp-01",
			Status: "running",
			Logs: &stubLogBuffer{
				content: strings.Join([]string{"INFO startup", "ERROR failed", "INFO healthy"}, "\n"),
			},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("mcp", "mcp-01")

	view := screen.renderProcessLogs()
	if !strings.Contains(view, "Filter logs:") {
		t.Fatalf("expected logs filter input in process logs footer")
	}
	if strings.Contains(view, "(in-memory)") {
		t.Fatalf("did not expect in-memory suffix in logs filter hint")
	}
	if got := screen.logsFilterInput.Placeholder; got != "substring" {
		t.Fatalf("placeholder = %q, want substring", got)
	}

	_, _ = screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("/")})
	if !screen.logsFilterActive {
		t.Fatalf("expected logs filter to become active")
	}

	_, _ = screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("error")})
	if screen.filteredProcessLogLines != 1 {
		t.Fatalf("filtered lines = %d, want 1", screen.filteredProcessLogLines)
	}
	if screen.totalProcessLogLines != 3 {
		t.Fatalf("total lines = %d, want 3", screen.totalProcessLogLines)
	}
	if !strings.Contains(strings.ToLower(screen.filteredProcessLogText), "error failed") {
		t.Fatalf("expected filtered content to include error line")
	}
	if !strings.Contains(screen.processLogsStatusText(), "/ filter") {
		t.Fatalf("expected status line to include slash filter hint")
	}
	if !strings.Contains(screen.processLogsStatusText(), "ctrl+o levels") {
		t.Fatalf("expected status line to include filter-settings hint")
	}
}

// TestChatScreen_ProcessLogsCopyFiltered verifies ctrl+y copies currently filtered logs.
func TestChatScreen_ProcessLogsCopyFiltered(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{
			ID:     "mcp-01",
			Status: "running",
			Logs: &stubLogBuffer{
				content: strings.Join([]string{"INFO startup", "ERROR failed", "ERROR retry"}, "\n"),
			},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("mcp", "mcp-01")

	copied := ""
	screen.copyLogsFn = func(text string) error {
		copied = text
		return nil
	}

	_, _ = screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("/")})
	_, _ = screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("error")})

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyCtrlY})
	if cmd == nil {
		t.Fatalf("expected copy command")
	}
	msg := cmd()
	if msg == nil {
		t.Fatalf("expected copy result message")
	}
	_, _ = screen.Update(msg)

	if strings.Count(copied, "ERROR") != 2 {
		t.Fatalf("expected two filtered error lines to be copied, got %q", copied)
	}
	if !strings.Contains(screen.logsCopyStatus, "Copied 2 lines") {
		t.Fatalf("expected copy success status, got %q", screen.logsCopyStatus)
	}
}

// TestChatScreen_ProcessLogsCopyFiltered_StripsANSI verifies ctrl+y copies plain text without ANSI styling sequences.
func TestChatScreen_ProcessLogsCopyFiltered_StripsANSI(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{
			ID:     "mcp-01",
			Status: "running",
			Logs: &stubLogBuffer{
				content: strings.Join([]string{
					"2026-02-27T15:42:59-07:00 \x1b[1;38;5;86mINFO\x1b[0m mcp-01: colored line",
					"2026-02-27T15:42:59-07:00 \x1b[1;38;5;63mDEBU\x1b[0m mcp-01: colored debug",
				}, "\n"),
			},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("mcp", "mcp-01")

	copied := ""
	screen.copyLogsFn = func(text string) error {
		copied = text
		return nil
	}

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyCtrlY})
	if cmd == nil {
		t.Fatalf("expected copy command")
	}
	msg := cmd()
	if msg == nil {
		t.Fatalf("expected copy result message")
	}
	_, _ = screen.Update(msg)

	if strings.Contains(copied, "\x1b[") {
		t.Fatalf("expected copied text without ANSI escapes, got %q", copied)
	}
	if !strings.Contains(copied, "INFO mcp-01: colored line") {
		t.Fatalf("expected visible info text to remain, got %q", copied)
	}
	if !strings.Contains(copied, "DEBU mcp-01: colored debug") {
		t.Fatalf("expected visible debug text to remain, got %q", copied)
	}
}

// TestChatScreen_ProcessLogsFuzzyToggle verifies modal-driven fuzzy mode toggles matching behavior.
func TestChatScreen_ProcessLogsFuzzyToggle(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{
			ID:     "mcp-01",
			Status: "running",
			Logs: &stubLogBuffer{
				content: strings.Join([]string{"service startup completed", "WARN retry"}, "\n"),
			},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("mcp", "mcp-01")

	_, _ = screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("/")})
	_, _ = screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("srvc cmpltd")})
	if screen.filteredProcessLogLines != 0 {
		t.Fatalf("expected substring mode to miss fuzzy query, got %d lines", screen.filteredProcessLogLines)
	}
	_, _ = screen.Update(tea.KeyMsg{Type: tea.KeyEnter})

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyCtrlO})
	if cmd == nil {
		t.Fatalf("expected logs filter modal command")
	}
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok {
		t.Fatalf("expected openModalMsg, got %T", msg)
	}
	if open.modal == nil || open.modal.id != modalIDLogsFilterSettings {
		t.Fatalf("expected %s modal", modalIDLogsFilterSettings)
	}

	_, cmd = screen.Update(modalResultMsg{
		ID:        modalIDLogsFilterSettings,
		Confirmed: true,
		Choice:    "logs-filter:toggle:mode",
		Selection: 0,
	})
	if screen.logsMatchMode != processLogMatchSubstring {
		t.Fatalf("expected live mode to remain substring until apply, got %s", screen.logsMatchMode.String())
	}
	if screen.filteredProcessLogLines != 0 {
		t.Fatalf("expected no live filter change before apply, got %d lines", screen.filteredProcessLogLines)
	}
	if cmd == nil {
		t.Fatalf("expected modal reopen command after toggle draft edit")
	}

	_, _ = screen.Update(modalResultMsg{
		ID:        modalIDLogsFilterSettings,
		Confirmed: true,
		Choice:    "logs-filter:apply",
	})
	if screen.logsMatchMode != processLogMatchFuzzy {
		t.Fatalf("expected fuzzy mode after apply, got %s", screen.logsMatchMode.String())
	}
	if screen.filteredProcessLogLines != 1 {
		t.Fatalf("expected fuzzy mode to match one line after apply, got %d", screen.filteredProcessLogLines)
	}
}

// TestChatScreen_ProcessLogsLevelToggles verifies modal level toggles trim visible lines.
func TestChatScreen_ProcessLogsLevelToggles(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{
			ID:     "mcp-01",
			Status: "running",
			Logs: &stubLogBuffer{
				content: strings.Join([]string{"INFO startup", "ERROR failed", "plain line"}, "\n"),
			},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("mcp", "mcp-01")

	_, _ = screen.Update(modalResultMsg{
		ID:        modalIDLogsFilterSettings,
		Confirmed: true,
		Choice:    "logs-filter:toggle:info",
		Selection: 1,
	})
	if screen.filteredProcessLogLines != 3 {
		t.Fatalf("expected no live level change before apply, got %d", screen.filteredProcessLogLines)
	}
	_, _ = screen.Update(modalResultMsg{
		ID:        modalIDLogsFilterSettings,
		Confirmed: true,
		Choice:    "logs-filter:toggle:error",
		Selection: 3,
	})
	_, _ = screen.Update(modalResultMsg{
		ID:        modalIDLogsFilterSettings,
		Confirmed: true,
		Choice:    "logs-filter:toggle:other",
		Selection: 6,
	})
	_, _ = screen.Update(modalResultMsg{
		ID:        modalIDLogsFilterSettings,
		Confirmed: true,
		Choice:    "logs-filter:apply",
	})
	if screen.filteredProcessLogLines != 0 {
		t.Fatalf("expected all three disabled levels to hide all lines, got %d lines", screen.filteredProcessLogLines)
	}
	if !strings.Contains(screen.logView.View(), "No log lines match the current filters.") {
		t.Fatalf("expected no-match message after disabling visible levels")
	}
}

// TestChatScreen_ProcessLogsFilterModalSelectionAdvance verifies toggle actions advance selection to the next row.
func TestChatScreen_ProcessLogsFilterModalSelectionAdvance(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{
			ID:     "mcp-01",
			Status: "running",
			Logs:   &stubLogBuffer{content: "INFO startup"},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("mcp", "mcp-01")

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyCtrlO})
	if cmd == nil {
		t.Fatalf("expected filter modal open command")
	}
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok || open.modal == nil {
		t.Fatalf("expected openModalMsg with modal, got %T", msg)
	}
	if open.modal.selection != 0 {
		t.Fatalf("initial modal selection = %d, want 0", open.modal.selection)
	}

	_, cmd = screen.Update(modalResultMsg{
		ID:        modalIDLogsFilterSettings,
		Confirmed: true,
		Choice:    "logs-filter:toggle:warn",
		Selection: 2,
		KeepOpen:  true,
	})
	if cmd == nil {
		t.Fatalf("expected modal refresh command after toggle")
	}
	msg = cmd()
	open, ok = msg.(openModalMsg)
	if !ok || open.modal == nil {
		t.Fatalf("expected openModalMsg with modal, got %T", msg)
	}
	if open.modal.selection != 3 {
		t.Fatalf("refreshed modal selection = %d, want 3", open.modal.selection)
	}
}

// TestModal_ProcessLogsFilterKeys verifies logs filter modal space/enter/esc semantics.
func TestModal_ProcessLogsFilterKeys(t *testing.T) {
	t.Parallel()
	modal := newMenuModalWithSelection(
		"Process log filters",
		[]string{"Toggle match mode and visible log levels."},
		[]modalOption{
			{Label: "Match mode: substring", Value: "logs-filter:toggle:mode"},
			{Label: "INFO level: on", Value: "logs-filter:toggle:info"},
			{Label: "WARN level: on", Value: "logs-filter:toggle:warn"},
		},
		modalIDLogsFilterSettings,
		1,
	)
	if modal == nil {
		t.Fatalf("expected modal")
	}

	_, cmd := modal.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune(" ")})
	if cmd == nil {
		t.Fatalf("expected space command")
	}
	msg := cmd()
	result, ok := msg.(modalResultMsg)
	if !ok {
		t.Fatalf("expected modalResultMsg, got %T", msg)
	}
	if !result.Confirmed || !result.KeepOpen || result.Choice != "logs-filter:toggle:info" || result.Selection != 1 {
		t.Fatalf("unexpected space result: %#v", result)
	}

	_, cmd = modal.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if cmd == nil {
		t.Fatalf("expected enter command")
	}
	msg = cmd()
	result, ok = msg.(modalResultMsg)
	if !ok {
		t.Fatalf("expected modalResultMsg, got %T", msg)
	}
	if !result.Confirmed || result.KeepOpen || result.Choice != "logs-filter:apply" {
		t.Fatalf("unexpected enter result: %#v", result)
	}

	_, cmd = modal.Update(tea.KeyMsg{Type: tea.KeyEsc})
	if cmd == nil {
		t.Fatalf("expected esc command")
	}
	msg = cmd()
	result, ok = msg.(modalResultMsg)
	if !ok {
		t.Fatalf("expected modalResultMsg, got %T", msg)
	}
	if result.Confirmed {
		t.Fatalf("expected esc to cancel, got %#v", result)
	}
}

// TestChatScreen_ProcessLogsFilterModalReset verifies reset restores default mode and level toggles.
func TestChatScreen_ProcessLogsFilterModalReset(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{
			ID:     "mcp-01",
			Status: "running",
			Logs: &stubLogBuffer{
				content: strings.Join([]string{"INFO startup", "DEBUG trace"}, "\n"),
			},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("mcp", "mcp-01")

	_, _ = screen.Update(modalResultMsg{ID: modalIDLogsFilterSettings, Confirmed: true, Choice: "logs-filter:toggle:mode", Selection: 0})
	_, _ = screen.Update(modalResultMsg{ID: modalIDLogsFilterSettings, Confirmed: true, Choice: "logs-filter:toggle:info", Selection: 1})
	_, _ = screen.Update(modalResultMsg{ID: modalIDLogsFilterSettings, Confirmed: true, Choice: "logs-filter:apply"})
	if screen.logsMatchMode != processLogMatchFuzzy {
		t.Fatalf("expected fuzzy mode after staged apply")
	}
	if screen.logsLevelFilters.ShowInfo {
		t.Fatalf("expected INFO to be disabled after staged apply")
	}

	_, _ = screen.Update(modalResultMsg{ID: modalIDLogsFilterSettings, Confirmed: true, Choice: "logs-filter:reset", Selection: 7})
	_, _ = screen.Update(modalResultMsg{ID: modalIDLogsFilterSettings, Confirmed: true, Choice: "logs-filter:apply"})
	if screen.logsMatchMode != processLogMatchSubstring {
		t.Fatalf("expected reset to restore substring mode, got %s", screen.logsMatchMode.String())
	}
	if !screen.logsLevelFilters.ShowInfo || !screen.logsLevelFilters.ShowDebug {
		t.Fatalf("expected reset to re-enable all levels")
	}
}

// TestChatScreen_ProcessLogsFilterModalCancel verifies esc/cancel discards pending draft edits.
func TestChatScreen_ProcessLogsFilterModalCancel(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{
			ID:     "mcp-01",
			Status: "running",
			Logs: &stubLogBuffer{
				content: strings.Join([]string{"service startup completed", "WARN retry"}, "\n"),
			},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("mcp", "mcp-01")

	_, _ = screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("/")})
	_, _ = screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("srvc cmpltd")})
	if screen.filteredProcessLogLines != 0 {
		t.Fatalf("expected no match in substring mode before modal edits")
	}
	_, _ = screen.Update(tea.KeyMsg{Type: tea.KeyEnter})

	_, _ = screen.Update(modalResultMsg{
		ID:        modalIDLogsFilterSettings,
		Confirmed: true,
		Choice:    "logs-filter:toggle:mode",
		Selection: 0,
	})
	if screen.logsMatchMode != processLogMatchSubstring {
		t.Fatalf("expected live mode unchanged before apply")
	}
	_, _ = screen.Update(modalResultMsg{
		ID:        modalIDLogsFilterSettings,
		Confirmed: false,
		Selection: 0,
	})
	_, _ = screen.Update(modalResultMsg{
		ID:        modalIDLogsFilterSettings,
		Confirmed: true,
		Choice:    "logs-filter:apply",
	})
	if screen.logsMatchMode != processLogMatchSubstring {
		t.Fatalf("expected cancel to preserve prior mode, got %s", screen.logsMatchMode.String())
	}
	if screen.filteredProcessLogLines != 0 {
		t.Fatalf("expected no fuzzy match after cancel, got %d lines", screen.filteredProcessLogLines)
	}
}

// TestDetectProcessLogLevel_TokenParsing verifies level parsing uses the level token, not arbitrary substrings.
func TestDetectProcessLogLevel_TokenParsing(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name string
		line string
		want processLogLevel
	}{
		{
			name: "info token",
			line: "2026-02-27T15:12:58-07:00 INFO mcp-01: started",
			want: processLogLevelInfo,
		},
		{
			name: "debug token with notifications payload",
			line: "2026-02-27T15:06:09-07:00 DEBU mcp-01: mcp http request rpc_method=notifications/initialized",
			want: processLogLevelDebug,
		},
		{
			name: "ansi debug token with notifications payload",
			line: "2026-02-27T15:06:09-07:00 \x1b[1;94mDEBU\x1b[0m \x1b[1;2mmcp-01:\x1b[0m mcp http request rpc_method=notifications/initialized",
			want: processLogLevelDebug,
		},
		{
			name: "notifications text without level token",
			line: "rpc_method=notifications/initialized",
			want: processLogLevelOther,
		},
	}
	for _, testCase := range cases {
		t.Run(testCase.name, func(t *testing.T) {
			if got := detectProcessLogLevel(testCase.line); got != testCase.want {
				t.Fatalf("detectProcessLogLevel(%q) = %v, want %v", testCase.line, got, testCase.want)
			}
		})
	}
}

// TestChatScreen_ProcessLogsFilter_DebugNotMisclassifiedAsInfo verifies DEBUG lines containing "notifications" survive INFO-only toggles.
func TestChatScreen_ProcessLogsFilter_DebugNotMisclassifiedAsInfo(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{
			ID:     "mcp-01",
			Status: "running",
			Logs: &stubLogBuffer{
				content: strings.Join([]string{
					"2026-02-27T15:12:58-07:00 INFO mcp-01: started",
					"2026-02-27T15:12:59-07:00 DEBU mcp-01: mcp http request rpc_method=notifications/initialized",
				}, "\n"),
			},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("mcp", "mcp-01")
	screen.refreshActiveProcess()

	screen.logsLevelFilters = processLogLevelFilters{
		ShowInfo:  false,
		ShowWarn:  false,
		ShowError: false,
		ShowDebug: true,
		ShowFatal: false,
		ShowOther: false,
	}
	screen.applyProcessLogFilter(true)

	if screen.filteredProcessLogLines != 1 {
		t.Fatalf("filtered lines = %d, want 1", screen.filteredProcessLogLines)
	}
	if !strings.Contains(screen.filteredProcessLogText, "DEBU mcp-01") {
		t.Fatalf("expected debug line to remain visible, got %q", screen.filteredProcessLogText)
	}
	if strings.Contains(screen.filteredProcessLogText, "INFO mcp-01") {
		t.Fatalf("expected info line to be filtered out, got %q", screen.filteredProcessLogText)
	}
}

// TestChatScreen_SidebarGeometryStableAcrossContent verifies sidebar pane widths stay fixed regardless of list content.
func TestChatScreen_SidebarGeometryStableAcrossContent(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	store := newChatStore()
	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(150, 40)

	chatOuter, _ := screen.sidebarPaneOuterHeights(screen.sidebarHeight())
	assertPaneWidths := func(sidebar string) {
		t.Helper()
		lines := strings.Split(sidebar, "\n")
		if len(lines) < chatOuter {
			t.Fatalf("sidebar lines = %d, want at least %d", len(lines), chatOuter)
		}
		maxWidth := func(rows []string) int {
			width := 0
			for _, row := range rows {
				value := lipgloss.Width(row)
				if value > width {
					width = value
				}
			}
			return width
		}
		topWidth := maxWidth(lines[:chatOuter])
		bottomWidth := maxWidth(lines[chatOuter:])
		if topWidth != screen.sidebarW {
			t.Fatalf("chat pane width = %d, want %d", topWidth, screen.sidebarW)
		}
		if bottomWidth != screen.sidebarW {
			t.Fatalf("process pane width = %d, want %d", bottomWidth, screen.sidebarW)
		}
	}

	emptySidebar := screen.renderSidebar()
	assertPaneWidths(emptySidebar)

	store.add(&chatSession{
		ID:       "chat-01",
		Title:    strings.Repeat("Graph chat (mcp-01) ", 8),
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Pending:  true,
		Viewport: defaultViewport(),
	})
	store.add(&chatSession{
		ID:       "chat-02",
		Title:    "Graph chat (mcp-01)",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
	})
	store.setActiveByID("chat-02")
	screen.syncLists()

	filledSidebar := screen.renderSidebar()
	assertPaneWidths(filledSidebar)
	if lipgloss.Width(emptySidebar) != lipgloss.Width(filledSidebar) {
		t.Fatalf("sidebar width changed from %d to %d", lipgloss.Width(emptySidebar), lipgloss.Width(filledSidebar))
	}
}

// TestChatScreen_InputHotkeysPassThrough verifies composer focus types manage/kill runes.
func TestChatScreen_InputHotkeysPassThrough(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
	})
	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(120, 32)
	screen.setFocus(chatFocusInput)

	assertNoModal := func(key string, cmd tea.Cmd) {
		t.Helper()
		if cmd == nil {
			return
		}
		msg := cmd()
		if _, ok := msg.(openModalMsg); ok {
			t.Fatalf("expected no modal command for %s in composer focus", key)
		}
	}

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("m")})
	assertNoModal("m", cmd)
	_, cmd = screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("x")})
	assertNoModal("x", cmd)
	if got := screen.textarea.Value(); got != "mx" {
		t.Fatalf("expected composer input to include typed runes, got %q", got)
	}
}

// TestChatScreen_ManageRootFromSidebar verifies manage opens root selector from sidebar focus.
func TestChatScreen_ManageRootFromSidebar(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
	})
	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(120, 32)
	screen.setFocus(chatFocusChats)

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("m")})
	if cmd == nil {
		t.Fatalf("expected manage modal command")
	}
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok {
		t.Fatalf("expected openModalMsg, got %T", msg)
	}
	if open.modal == nil || open.modal.id != "manage-root" {
		t.Fatalf("expected manage-root modal")
	}
}

// TestChatScreen_ManageChatsIncludesCreateActions verifies manage chats always offers create actions.
func TestChatScreen_ManageChatsIncludesCreateActions(t *testing.T) {
	t.Parallel()
	screen := newChatScreen(newStubServiceForTUI(t), newChatStore()).(*chatScreen)
	modal := screen.newManageChatsModal()
	if modal == nil {
		t.Fatalf("expected manage chats modal")
	}
	var foundGraphDefault bool
	var foundGraphCustom bool
	var foundGuide bool
	for _, option := range modal.options {
		switch option.Value {
		case "manage:chat:new:graph-default":
			foundGraphDefault = true
		case "manage:chat:new:graph-custom":
			foundGraphCustom = true
		case "manage:chat:new:getting-started":
			foundGuide = true
		}
	}
	if !foundGraphDefault || !foundGraphCustom || !foundGuide {
		t.Fatalf("expected create chat actions in manage chats modal")
	}
}

// TestChatScreen_ManageChatsCreateGraphDefaultCmd verifies create-chat actions route to app-level commands.
func TestChatScreen_ManageChatsCreateGraphDefaultCmd(t *testing.T) {
	t.Parallel()
	screen := newChatScreen(newStubServiceForTUI(t), newChatStore()).(*chatScreen)
	cmd := screen.handleManageChoice("manage:chat:new:graph-default")
	if cmd == nil {
		t.Fatalf("expected create chat command")
	}
	msg := cmd()
	createMsg, ok := msg.(createWorkspaceChatMsg)
	if !ok {
		t.Fatalf("expected createWorkspaceChatMsg, got %T", msg)
	}
	if createMsg.Kind != chatKindGraph || createMsg.Custom {
		t.Fatalf("unexpected create chat payload: %#v", createMsg)
	}
}

// TestFramedFormScreens_SetSize_ConstrainsViewWidth verifies framed forms never overflow terminal width.
func TestFramedFormScreens_SetSize_ConstrainsViewWidth(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	info := RepoVersionOptions{Versioned: true, LatestRelease: "v0.1.0", LatestSemver: "v0.1.0"}
	store := newChatStore()
	cases := []struct {
		name   string
		screen screen
	}{
		{name: "inspect", screen: newInspectScreen(service)},
		{name: "inspect-version", screen: newInspectVersionScreen(service, InspectPlan{SourceURL: "https://github.com/org/repo.git"}, info, "", false)},
		{name: "dgraph", screen: newDgraphScreen(service)},
		{name: "env-entry", screen: newEnvEntryScreen(service)},
		{name: "chat-setup", screen: newChatSetup(service, store, chatKindGettingStarted, "guide")},
	}
	const width = 80
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			tc.screen.SetSize(width, 24)
			max := 0
			for _, line := range strings.Split(tc.screen.View(), "\n") {
				value := lipgloss.Width(line)
				if value > max {
					max = value
				}
			}
			if max > width {
				t.Fatalf("view width = %d, want <= %d", max, width)
			}
		})
	}
}

// TestContextHelpers covers chat context builder.
func TestContextHelpers(t *testing.T) {
	t.Parallel()
	session := &chatSession{Kind: chatKindGettingStarted, Guide: "guide"}
	if buildChatPrompt(session, "hello", nil) == "" {
		t.Fatalf("expected prompt")
	}
}

// TestMarkdownScreen_Update covers markdown screen update handling.
func TestMarkdownScreen_Update(t *testing.T) {
	t.Parallel()
	screen := newMarkdownScreen(screenReadme, "Title", "# Hello").(*markdownScreen)
	screen.Update(tea.WindowSizeMsg{Width: 80, Height: 24})
}

// TestMarkdownScreen_SetSize_ConstrainsViewWidth verifies markdown screens stay within terminal width.
func TestMarkdownScreen_SetSize_ConstrainsViewWidth(t *testing.T) {
	t.Parallel()
	screen := newMarkdownScreen(screenReadme, "Title", "# Hello").(*markdownScreen)
	screen.SetSize(70, 24)
	max := 0
	for _, line := range strings.Split(screen.View(), "\n") {
		value := lipgloss.Width(line)
		if value > max {
			max = value
		}
	}
	if max > 70 {
		t.Fatalf("markdown view width = %d, want <= %d", max, 70)
	}
}

// TestInspectScreens_SetSize_ConstrainsViewHeight verifies inspect screens stay within provided height.
func TestInspectScreens_SetSize_ConstrainsViewHeight(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	info := RepoVersionOptions{Versioned: true, LatestRelease: "v0.1.0", LatestSemver: "v0.1.0"}
	cases := []struct {
		name   string
		screen screen
	}{
		{name: "inspect", screen: newInspectScreen(service)},
		{name: "inspect-version", screen: newInspectVersionScreen(service, InspectPlan{SourceURL: "https://github.com/org/repo.git"}, info, "", false)},
	}
	const width = 84
	const height = 22
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			tc.screen.SetSize(width, height)
			renderedHeight := lipgloss.Height(tc.screen.View())
			if renderedHeight > height {
				t.Fatalf("view height = %d, want <= %d", renderedHeight, height)
			}
		})
	}
}

// TestDgraphUnavailableError_Type verifies error construction.
func TestDgraphUnavailableError_Type(t *testing.T) {
	t.Parallel()
	err := NewDgraphUnavailableError("")
	if err == nil {
		t.Fatalf("expected error")
	}
	_ = err.Error()
}

// TestChatAuth_MissingProvider verifies auth guard errors.
func TestChatAuth_MissingProvider(t *testing.T) {
	t.Parallel()
	screen := newChatScreen(newStubServiceForTUI(t), newChatStore()).(*chatScreen)
	err := screen.ensureChatAuth(&chatSession{Provider: "missing"})
	if err == nil {
		t.Fatalf("expected auth error")
	}
}

// TestGraphOptionHelpers covers graph option filtering.
func TestGraphOptionHelpers(t *testing.T) {
	t.Parallel()
	options := dedupeGraphOptions([]GraphOption{
		{Name: "local", Addr: "localhost:9080"},
		{Name: "local", Addr: "localhost:9080"},
	})
	if len(options) != 1 {
		t.Fatalf("expected deduped options")
	}
}

// TestViewportDefault verifies viewport helpers.
func TestViewportDefault(t *testing.T) {
	t.Parallel()
	if defaultViewport().Width != 0 {
		t.Fatalf("expected default viewport")
	}
}

// TestChatCompletion_Request guards ensure chat request path.
func TestChatCompletion_Request(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.config.Chat.MaxTokens = 12000
	called := false
	service.mcpChatFn = func(req MCPChatRequest) (string, error) {
		called = true
		if len(req.InstanceIDs) != 1 || req.InstanceIDs[0] != "mcp-1" {
			t.Fatalf("instance ids = %#v, want [mcp-1]", req.InstanceIDs)
		}
		if req.MaxTokens != 12000 {
			t.Fatalf("max tokens = %d, want %d", req.MaxTokens, 12000)
		}
		return "ok", nil
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	session := &chatSession{ID: "chat-01", Kind: chatKindGraph, MCPServers: []string{"mcp-1"}, GraphRefs: []string{"local"}, Provider: "openai", Model: "gpt-4o-mini"}
	cmd := screen.requestCompletion(session, "hello")
	if cmd == nil {
		t.Fatalf("expected request completion cmd")
	}
	msg := cmd()
	batch, ok := msg.(tea.BatchMsg)
	if !ok {
		t.Fatalf("expected tea.BatchMsg, got %T", msg)
	}
	for _, command := range batch {
		if command == nil {
			continue
		}
		_ = command()
	}
	if !called {
		t.Fatalf("expected MCP chat completion call")
	}
}

// TestContextSearchWithMissingService covers nil service handling.
func TestContextSearchWithMissingService(t *testing.T) {
	t.Parallel()
	screen := &chatScreen{}
	cmd := screen.requestCompletion(&chatSession{ID: "chat-01"}, "hello")
	if cmd != nil {
		t.Fatalf("expected nil cmd for missing service")
	}
}

// TestServiceSearchContext_NoGraphs covers search handling with default graph.
func TestServiceSearchContext_NoGraphs(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	_, _ = service.SearchContext(context.Background(), SearchRequest{})
}

// TestChatScreen_StreamTick ensures streamed assistant responses append incrementally.
func TestChatScreen_StreamTick(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
	})
	screen.store.setActiveByID("chat-01")
	screen.SetSize(100, 30)
	cmd := screen.handleChatResponse(chatResponseMsg{SessionID: "chat-01", Response: "streamed reply"})
	if cmd == nil {
		t.Fatalf("expected stream tick command")
	}
	for i := 0; i < 8; i++ {
		_, _ = screen.Update(chatStreamTickMsg{})
	}
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	if len(session.Messages) == 0 {
		t.Fatalf("expected assistant message")
	}
	last := session.Messages[len(session.Messages)-1]
	if last.Role != "assistant" {
		t.Fatalf("expected assistant role, got %q", last.Role)
	}
	if last.Content == "" {
		t.Fatalf("expected streamed content")
	}
}

// TestChatScreen_EmptyResponse opens an actionable error modal for empty provider output.
func TestChatScreen_EmptyResponse(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
	})
	cmd := screen.handleChatResponse(chatResponseMsg{SessionID: "chat-01", Response: "   "})
	if cmd == nil {
		t.Fatalf("expected modal command")
	}
	msg := cmd()
	modalMsg, ok := msg.(openModalMsg)
	if !ok {
		t.Fatalf("expected openModalMsg, got %T", msg)
	}
	if modalMsg.modal == nil || modalMsg.modal.id != "chat-empty" {
		t.Fatalf("expected chat-empty modal, got %#v", modalMsg.modal)
	}
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	if len(session.Messages) != 0 {
		t.Fatalf("expected no assistant message for empty response")
	}
}

// TestChatScreen_WorkerProgress ensures MCP worker progress updates chat status.
func TestChatScreen_WorkerProgress(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Kind:     chatKindGraph,
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
		Pending:  true,
	})
	cmd := screen.handleChatWorkerEvent(chatWorkerEventMsg{
		SessionID: "chat-01",
		Event: chatWorkerEvent{
			Kind:     chatWorkerEventProgress,
			Progress: "Step 1/8: planning tool actions",
		},
	})
	if cmd != nil {
		_ = cmd()
	}
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	if session.PendingStatus == "" {
		t.Fatalf("expected pending status")
	}
	if len(session.PendingSteps) != 1 {
		t.Fatalf("pending steps len = %d, want 1", len(session.PendingSteps))
	}
	if len(session.Messages) != 1 {
		t.Fatalf("messages len = %d, want 1", len(session.Messages))
	}
	if session.Messages[0].Role != "progress" {
		t.Fatalf("expected progress role, got %q", session.Messages[0].Role)
	}
	if !strings.Contains(session.Messages[0].Content, "Step 1/8") {
		t.Fatalf("expected persisted progress content, got %q", session.Messages[0].Content)
	}
}

// TestChatScreen_RunCompletionWorker_HidesPlannerProgress verifies planner progress callbacks can be disabled via config.
func TestChatScreen_RunCompletionWorker_HidesPlannerProgress(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	disabled := false
	service.config.TUI.ShowPlannerProgress = &disabled
	progressCallbackPresent := true
	service.mcpChatFn = func(req MCPChatRequest) (string, error) {
		progressCallbackPresent = req.Progress != nil
		if req.Stream != nil {
			req.Stream("done")
		}
		return "done", nil
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	session := &chatSession{
		ID:         "chat-01",
		Title:      "Graph chat",
		Kind:       chatKindGraph,
		Provider:   "openai",
		Model:      "gpt-4o-mini",
		MCPServers: []string{"mcp-1"},
		Viewport:   defaultViewport(),
	}
	events := make(chan chatWorkerEvent, 8)
	cmd := screen.runCompletionWorker(session, "list repos", 512, events)
	if cmd == nil {
		t.Fatalf("expected worker command")
	}
	_ = cmd()
	if progressCallbackPresent {
		t.Fatalf("expected progress callback to be nil when show_planner_progress=false")
	}
}

// TestChatScreen_EmitWorkerProgress_NoDropUnderBackpressure verifies progress events are delivered when buffers briefly fill.
func TestChatScreen_EmitWorkerProgress_NoDropUnderBackpressure(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	events := make(chan chatWorkerEvent, 1)
	events <- chatWorkerEvent{Kind: chatWorkerEventDelta, Delta: "prefill"}
	go func() {
		time.Sleep(15 * time.Millisecond)
		<-events
	}()
	screen.emitChatWorkerProgress(events, MCPChatProgress{Detail: "Step 1: planning tool actions"})
	select {
	case event := <-events:
		if event.Kind != chatWorkerEventProgress {
			t.Fatalf("event kind = %d, want %d", event.Kind, chatWorkerEventProgress)
		}
		if strings.TrimSpace(event.Progress) == "" {
			t.Fatalf("expected non-empty progress label")
		}
	case <-time.After(250 * time.Millisecond):
		t.Fatalf("expected progress event delivery under backpressure")
	}
}

// TestChatScreen_WorkerDelta ensures streamed deltas append to an assistant draft while pending.
func TestChatScreen_WorkerDelta(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
		Messages: []chatMessage{
			{Role: "user", Content: "hello"},
		},
		Pending: true,
	})
	_ = screen.handleChatWorkerEvent(chatWorkerEventMsg{
		SessionID: "chat-01",
		Event: chatWorkerEvent{
			Kind:  chatWorkerEventDelta,
			Delta: "streamed",
		},
	})
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	if !session.PendingStreamed {
		t.Fatalf("expected pending streamed flag")
	}
	if len(session.Messages) < 2 {
		t.Fatalf("expected assistant draft message")
	}
	last := session.Messages[len(session.Messages)-1]
	if last.Role != "assistant" {
		t.Fatalf("expected assistant role, got %q", last.Role)
	}
	if last.Content != "streamed" {
		t.Fatalf("assistant content = %q, want %q", last.Content, "streamed")
	}
}

// TestChatScreen_WorkerDelta_StreamMeta ensures stream metadata deltas route to progress state.
func TestChatScreen_WorkerDelta_StreamMeta(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Kind:     chatKindGraph,
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
		Pending:  true,
	})
	_ = screen.handleChatWorkerEvent(chatWorkerEventMsg{
		SessionID: "chat-01",
		Event: chatWorkerEvent{
			Kind:  chatWorkerEventDelta,
			Delta: "[hylla-stream:reasoning]looking at artifact metadata",
		},
	})
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	if session.PendingStatus == "" {
		t.Fatalf("expected pending status from stream metadata")
	}
	if len(session.PendingTrace) == 0 {
		t.Fatalf("expected pending trace from stream metadata")
	}
	if len(session.Messages) != 1 {
		t.Fatalf("expected one persisted progress message, got %d", len(session.Messages))
	}
	if session.Messages[0].Role != "progress" {
		t.Fatalf("expected progress role, got %q", session.Messages[0].Role)
	}
	if strings.TrimSpace(session.Messages[0].Content) == "" {
		t.Fatalf("expected non-empty progress message content")
	}
}

// TestChatScreen_HandleResponse_AfterWorkerDelta ensures final responses overwrite streamed drafts without local tick animation.
func TestChatScreen_HandleResponse_AfterWorkerDelta(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
		Messages: []chatMessage{
			{Role: "user", Content: "hello"},
			{Role: "assistant", Content: "stre"},
		},
		Pending:         true,
		PendingStreamed: true,
	})
	cmd := screen.handleChatResponse(chatResponseMsg{SessionID: "chat-01", Response: "streamed reply"})
	if cmd != nil {
		t.Fatalf("expected no stream-tick command after worker deltas")
	}
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	last := session.Messages[len(session.Messages)-1]
	if last.Content != "streamed reply" {
		t.Fatalf("assistant content = %q, want %q", last.Content, "streamed reply")
	}
}

// TestChatScreen_HandleResponse_PersistsProgressTrace ensures graph traces persist in chat history.
func TestChatScreen_HandleResponse_PersistsProgressTrace(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:            "chat-01",
		Title:         "Graph chat",
		Kind:          chatKindGraph,
		Provider:      "openai",
		Model:         "gpt-4o-mini",
		Viewport:      defaultViewport(),
		Pending:       true,
		PendingStatus: "Step 3: finalizing answer",
		PendingTrace: []string{
			"Step 1: planning tool actions",
			"Step 2: completed mcp-01.hylla.artifact.list",
		},
	})
	cmd := screen.handleChatResponse(chatResponseMsg{SessionID: "chat-01", Response: "final answer"})
	if cmd == nil {
		t.Fatalf("expected stream tick command")
	}
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	foundProgress := false
	for _, message := range session.Messages {
		if message.Role == "progress" && strings.Contains(message.Content, "Execution trace") {
			foundProgress = true
			break
		}
	}
	if !foundProgress {
		t.Fatalf("expected persisted progress transcript entry")
	}
}

// TestChatScreen_HandleResponse_LiveProgressSkipsSummary ensures live progress history does not duplicate completion summary blocks.
func TestChatScreen_HandleResponse_LiveProgressSkipsSummary(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:                  "chat-01",
		Title:               "Graph chat",
		Kind:                chatKindGraph,
		Provider:            "openai",
		Model:               "gpt-4o-mini",
		Viewport:            defaultViewport(),
		Pending:             true,
		PendingStatus:       "Step 2: finalizing answer",
		PendingProgressLive: true,
		PendingTrace: []string{
			"Step 1: planning tool actions",
			"Step 2: completed mcp-01.hylla.artifact.list",
		},
		Messages: []chatMessage{
			{Role: "progress", Content: "Step 1: planning tool actions"},
		},
	})
	cmd := screen.handleChatResponse(chatResponseMsg{SessionID: "chat-01", Response: "final answer"})
	if cmd == nil {
		t.Fatalf("expected stream tick command")
	}
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	for _, message := range session.Messages {
		if message.Role == "progress" && strings.Contains(message.Content, "Execution trace") {
			t.Fatalf("did not expect duplicated execution-trace summary when live progress is present")
		}
	}
}

// TestChatScreen_RenderChat_LiveProgressKeepsStatus verifies pending status remains visible when live progress rows are persisted.
func TestChatScreen_RenderChat_LiveProgressKeepsStatus(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:                  "chat-01",
		Title:               "Graph chat",
		Kind:                chatKindGraph,
		Provider:            "openai",
		Model:               "gpt-4o-mini",
		Viewport:            defaultViewport(),
		Pending:             true,
		PendingStatus:       "Step 2: finalizing answer",
		PendingProgressLive: true,
		Messages: []chatMessage{
			{Role: "progress", Content: "Step 1: planning tool actions"},
		},
	})
	screen.store.setActiveByID("chat-01")
	screen.SetSize(120, 32)
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	screen.ensureViewportForSession(session)
	screen.renderSession(session)
	rendered := screen.renderChat(session)
	if !strings.Contains(rendered, "Step 2: finalizing answer") {
		t.Fatalf("expected pending status in render, got %q", rendered)
	}
}

// TestChatScreen_RenderHeightStableWithPendingRows verifies progress rows don't grow the chat pane height.
func TestChatScreen_RenderHeightStableWithPendingRows(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
		Messages: []chatMessage{
			{Role: "user", Content: "hello"},
			{Role: "assistant", Content: "world"},
		},
	})
	screen.store.setActiveByID("chat-01")
	screen.SetSize(120, 32)
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	screen.ensureViewportForSession(session)
	screen.renderSession(session)
	baseHeight := lipgloss.Height(screen.renderChat(session))
	session.Pending = true
	session.PendingStatus = "Step 1/8: planning tool actions"
	session.PendingSteps = []string{
		"Step 1/8: planning tool actions",
		"Step 1/8: executing 2 tool call(s)",
		"Step 1/8: completed mcp-01.hylla.graph.list",
	}
	screen.ensureViewportForSession(session)
	screen.renderSession(session)
	pendingHeight := lipgloss.Height(screen.renderChat(session))
	if pendingHeight != baseHeight {
		t.Fatalf("chat height changed with pending rows: got %d, want %d", pendingHeight, baseHeight)
	}
}

// TestBuildChatPrompt_NoDuplicateTrailingUser verifies the latest user turn is not duplicated.
func TestBuildChatPrompt_NoDuplicateTrailingUser(t *testing.T) {
	t.Parallel()
	session := &chatSession{
		Kind: chatKindGraph,
		Messages: []chatMessage{
			{Role: "user", Content: "hello"},
		},
	}
	prompt := buildChatPrompt(session, "hello", nil)
	if strings.Count(prompt, "User: hello") != 1 {
		t.Fatalf("expected one trailing user turn, got prompt: %q", prompt)
	}
}

// TestBuildChatPrompt_IncludesEntireHistory verifies all prior chat turns are preserved in the prompt.
func TestBuildChatPrompt_IncludesEntireHistory(t *testing.T) {
	t.Parallel()
	session := &chatSession{
		Kind: chatKindGraph,
		Messages: []chatMessage{
			{Role: "user", Content: "first question"},
			{Role: "assistant", Content: "first answer"},
			{Role: "user", Content: "second question"},
			{Role: "assistant", Content: "second answer"},
		},
	}
	prompt := buildChatPrompt(session, "third question", nil)
	for _, expected := range []string{
		"User: first question",
		"Assistant: first answer",
		"User: second question",
		"Assistant: second answer",
		"User: third question",
	} {
		if !strings.Contains(prompt, expected) {
			t.Fatalf("prompt missing history line %q: %q", expected, prompt)
		}
	}
}

// TestBuildChatPrompt_ExcludesProgressTranscript verifies control/progress rows are omitted from model prompts.
func TestBuildChatPrompt_ExcludesProgressTranscript(t *testing.T) {
	t.Parallel()
	session := &chatSession{
		Kind: chatKindGraph,
		Messages: []chatMessage{
			{Role: "user", Content: "first question"},
			{Role: "progress", Content: "Execution trace\n- Step 1: planning"},
			{Role: "assistant", Content: "first answer"},
		},
	}
	prompt := buildChatPrompt(session, "next question", nil)
	if strings.Contains(prompt, "Planner:") {
		t.Fatalf("prompt unexpectedly includes planner role: %q", prompt)
	}
	if strings.Contains(prompt, "Execution trace") {
		t.Fatalf("prompt unexpectedly includes progress transcript: %q", prompt)
	}
	for _, expected := range []string{
		"User: first question",
		"Assistant: first answer",
		"User: next question",
	} {
		if !strings.Contains(prompt, expected) {
			t.Fatalf("prompt missing expected line %q: %q", expected, prompt)
		}
	}
}

// TestTrimChatPromptToTokenBudget_TrimsOldTurns ensures token budgeting removes oldest turns first.
func TestTrimChatPromptToTokenBudget_TrimsOldTurns(t *testing.T) {
	t.Parallel()
	prompt := strings.Join([]string{
		"You are a Hylla graph assistant.",
		"",
		"Conversation:",
		"User: first question",
		"Assistant: first answer",
		"User: second question",
		"Assistant: second answer",
		"User: third question",
		"Assistant:",
	}, "\n")
	fullTokens, err := promptTokenCounter.countTokens("gpt-4o-mini", prompt)
	if err != nil {
		t.Fatalf("count tokens: %v", err)
	}
	if fullTokens < 16 {
		t.Fatalf("unexpectedly small token count: %d", fullTokens)
	}
	trimmed := trimChatPromptToTokenBudget(prompt, "gpt-4o-mini", fullTokens-8)
	if trimmed == prompt {
		t.Fatalf("expected prompt trim to run")
	}
	if !strings.Contains(trimmed, "User: third question") {
		t.Fatalf("expected newest turn to remain: %q", trimmed)
	}
	if strings.Contains(trimmed, "User: first question") {
		t.Fatalf("expected oldest turn to be removed: %q", trimmed)
	}
}

// TestChatFailureDetails_ObjectModeError verifies chat failure guidance for structured output parser errors.
func TestChatFailureDetails_ObjectModeError(t *testing.T) {
	t.Parallel()
	lines := chatFailureDetails(fmt.Errorf("graph chat tool loop failed: failed to parse object: no tool call generated"))
	if len(lines) < 3 {
		t.Fatalf("expected detailed guidance lines, got %#v", lines)
	}
	if !strings.Contains(lines[1], "structured output") {
		t.Fatalf("expected structured output guidance, got %#v", lines)
	}
	if !strings.Contains(lines[2], "object_mode") {
		t.Fatalf("expected object_mode guidance, got %#v", lines)
	}
}

// TestChatFailureDetails_ContextWindowError verifies explicit context window guidance for token-limit failures.
func TestChatFailureDetails_ContextWindowError(t *testing.T) {
	t.Parallel()
	lines := chatFailureDetails(fmt.Errorf("graph chat tool loop failed: provider context window exceeded: maximum context length reached"))
	if len(lines) < 3 {
		t.Fatalf("expected context window guidance, got %#v", lines)
	}
	if !strings.Contains(strings.ToLower(lines[1]), "context/token window") {
		t.Fatalf("expected context window guidance line, got %#v", lines)
	}
}

// TestChatSetupScreen_GraphDefaultSelection ensures a single graph is preselected.
func TestChatSetupScreen_GraphDefaultSelection(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{{ID: "mcp-1", ListenAddr: ":8090", Endpoint: "/mcp", GraphRefs: []string{"local"}}}
	screen := newChatSetup(service, newChatStore(), chatKindGraph, "guide").(*chatSetupScreen)
	screen.step = 2
	screen.buildGraphForm()
	if len(screen.mcpServers) != 1 {
		t.Fatalf("mcp servers len = %d, want 1", len(screen.mcpServers))
	}
	if screen.mcpServers[0] != "mcp-1" {
		t.Fatalf("mcp server = %q, want %q", screen.mcpServers[0], "mcp-1")
	}
}

// TestDefaultMCPListenAddr verifies listen-address defaults are deterministic.
func TestDefaultMCPListenAddr(t *testing.T) {
	t.Setenv("HYLLA_TUI_DEFAULT_MCP_LISTEN_ADDR", "")
	if got := defaultMCPListenAddr(); got != ":7389" {
		t.Fatalf("defaultMCPListenAddr = %q, want %q", got, ":7389")
	}
}

// TestDefaultMCPListenAddr_EnvOverride verifies tests and power users can override the deterministic default.
func TestDefaultMCPListenAddr_EnvOverride(t *testing.T) {
	t.Setenv("HYLLA_TUI_DEFAULT_MCP_LISTEN_ADDR", ":18090")
	if got := defaultMCPListenAddr(); got != ":18090" {
		t.Fatalf("defaultMCPListenAddr override = %q, want %q", got, ":18090")
	}
}
