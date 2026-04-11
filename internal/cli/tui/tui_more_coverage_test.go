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
	"github.com/charmbracelet/log"
	"github.com/charmbracelet/x/ansi"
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
	service.resolveSourceVersionFn = func(plan InspectPlan) (RepoVersionOptions, error) {
		if plan.SourceURL != "https://github.com/org/repo.git" {
			t.Fatalf("source URL = %q, want %q", plan.SourceURL, "https://github.com/org/repo.git")
		}
		return RepoVersionOptions{RunID: plan.RunID, GitRepo: true, LatestRelease: "v0.1.0", LatestSemver: "v0.1.0", Versioned: true}, nil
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

// TestHandleSourcePlan_LocalGitWorkflow verifies local Git sources enter the same version-selection workflow as remote sources.
func TestHandleSourcePlan_LocalGitWorkflow(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.resolveSourceVersionFn = func(plan InspectPlan) (RepoVersionOptions, error) {
		if plan.SourceDir != "/tmp/repo" {
			t.Fatalf("source dir = %q, want %q", plan.SourceDir, "/tmp/repo")
		}
		return RepoVersionOptions{
			GitRepo:       true,
			RunID:         "run-local",
			DefaultBranch: "main",
			Versioned:     true,
			BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
		}, nil
	}

	screen := newInspectScreen(service).(*inspectScreen)
	cmd := screen.handleSourcePlan(InspectPlan{SourceDir: "/tmp/repo"})
	if cmd == nil {
		t.Fatalf("expected command")
	}
	msg := cmd()
	push, ok := msg.(pushScreenMsg)
	if !ok {
		t.Fatalf("expected push screen msg, got %T", msg)
	}
	work, ok := push.screen.(*workScreen)
	if !ok {
		t.Fatalf("expected work screen, got %T", push.screen)
	}
	nextCmd, err := work.work()
	if err != nil {
		t.Fatalf("work failed: %v", err)
	}
	if nextCmd == nil {
		t.Fatalf("expected next command")
	}
	nextMsg := nextCmd()
	replace, ok := nextMsg.(replaceScreenMsg)
	if !ok {
		t.Fatalf("expected replace screen msg, got %T", nextMsg)
	}
	versionScreen, ok := replace.screen.(*inspectVersionScreen)
	if !ok {
		t.Fatalf("expected inspect version screen, got %T", replace.screen)
	}
	if versionScreen.plan.SourceDir != "/tmp/repo" {
		t.Fatalf("version screen source dir = %q, want %q", versionScreen.plan.SourceDir, "/tmp/repo")
	}
	if versionScreen.plan.Branch != "main" {
		t.Fatalf("version screen branch = %q, want %q", versionScreen.plan.Branch, "main")
	}
}

// TestHandleSourcePlan_LocalNonGitWorkflow verifies plain local directories skip Git selection and continue directly to runtime settings.
func TestHandleSourcePlan_LocalNonGitWorkflow(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.resolveSourceVersionFn = func(plan InspectPlan) (RepoVersionOptions, error) {
		if plan.SourceDir != "/tmp/non-git" {
			t.Fatalf("source dir = %q, want %q", plan.SourceDir, "/tmp/non-git")
		}
		return RepoVersionOptions{RunID: "run-local"}, nil
	}

	screen := newInspectScreen(service).(*inspectScreen)
	cmd := screen.handleSourcePlan(InspectPlan{SourceDir: "/tmp/non-git"})
	if cmd == nil {
		t.Fatalf("expected command")
	}
	msg := cmd()
	push, ok := msg.(pushScreenMsg)
	if !ok {
		t.Fatalf("expected push screen msg, got %T", msg)
	}
	work, ok := push.screen.(*workScreen)
	if !ok {
		t.Fatalf("expected work screen, got %T", push.screen)
	}
	nextCmd, err := work.work()
	if err != nil {
		t.Fatalf("work failed: %v", err)
	}
	if nextCmd == nil {
		t.Fatalf("expected next command")
	}
	nextMsg := nextCmd()
	replace, ok := nextMsg.(replaceScreenMsg)
	if !ok {
		t.Fatalf("expected replace screen msg, got %T", nextMsg)
	}
	runtimeScreen, ok := replace.screen.(*inspectScreen)
	if !ok {
		t.Fatalf("expected inspect runtime screen, got %T", replace.screen)
	}
	if runtimeScreen.phase != inspectPhaseRuntime {
		t.Fatalf("phase = %v, want runtime", runtimeScreen.phase)
	}
	if runtimeScreen.sourcePlan.SourceDir != "/tmp/non-git" {
		t.Fatalf("runtime source dir = %q, want %q", runtimeScreen.sourcePlan.SourceDir, "/tmp/non-git")
	}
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

// TestChatScreen_ProcessSelectionPersistsAcrossListRefresh verifies process-list rebuilds keep the selected process and log snapshot.
func TestChatScreen_ProcessSelectionPersistsAcrossListRefresh(t *testing.T) {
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

	screen.selectProcess("mcp", "mcp-02")
	if screen.activeProcessKind != "mcp" || screen.activeProcessID != "mcp-02" {
		t.Fatalf("expected selected process mcp-02, got kind=%q id=%q", screen.activeProcessKind, screen.activeProcessID)
	}
	if !strings.Contains(screen.filteredProcessLogText, "mcp-02: second") {
		t.Fatalf("expected second process logs before refresh, got %q", screen.filteredProcessLogText)
	}

	screen.syncProcessList()
	if screen.activeProcessKind != "mcp" || screen.activeProcessID != "mcp-02" {
		t.Fatalf("expected selection to persist after refresh, got kind=%q id=%q", screen.activeProcessKind, screen.activeProcessID)
	}
	if !strings.Contains(screen.filteredProcessLogText, "mcp-02: second") {
		t.Fatalf("expected second process logs after refresh, got %q", screen.filteredProcessLogText)
	}
	if strings.Contains(screen.filteredProcessLogText, "mcp-01: first") {
		t.Fatalf("expected refresh to preserve selected process logs, got %q", screen.filteredProcessLogText)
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

// TestChatScreen_ProcessLogsStatusShowsLogFile verifies the footer surfaces the persisted log file path.
func TestChatScreen_ProcessLogsStatusShowsLogFile(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{{
		ID:          "mcp-01",
		Status:      "running",
		LogFilePath: "/tmp/hylla/logs/mcp-01.log",
		Logs:        &stubLogBuffer{content: "INFO mcp boot"},
	}}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("mcp", "mcp-01")

	status := screen.processLogsStatusText()
	if !strings.Contains(status, "file ") {
		t.Fatalf("expected log file path in status, got %q", status)
	}
}

// TestChatScreen_HelpOmitsWorkspaceLogsShortcut verifies footer and modal help do not advertise the removed workspace-log shortcut.
func TestChatScreen_HelpOmitsWorkspaceLogsShortcut(t *testing.T) {
	t.Parallel()
	screen := newChatScreen(newStubServiceForTUI(t), newChatStore()).(*chatScreen)
	screen.SetSize(220, 32)
	screen.syncProcessList()
	screen.setFocus(chatFocusChats)

	if help := screen.Help(); strings.Contains(help, "workspace logs") {
		t.Fatalf("did not expect live help to include workspace logs shortcut, got %q", help)
	}
	modal := newShortcutModal(screen)
	if modal == nil {
		t.Fatalf("expected shortcuts modal")
	}
	if body := strings.Join(modal.body, "\n"); strings.Contains(body, "workspace logs") {
		t.Fatalf("did not expect shortcuts modal to include workspace logs, got %q", body)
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
	if !strings.Contains(screen.processLogsStatusText(), "view compact") {
		t.Fatalf("expected status line to include display mode hint")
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

// TestCompactProcessLogLine_ReordersCounts verifies compact mode front-loads progress counts and identity.
func TestCompactProcessLogLine_ReordersCounts(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:07-07:00 INFO inspect-01: batch ingest progress finished=13 failed=2 stopped=0 running=4 total=19 version=ansi/v0.11.6 repo_id=github.com/charmbracelet/x/ansi artifact_id=github.com/charmbracelet/x/ansi`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"INFO",
		"inspect-01",
		"x/ansi",
		"ansi/v0.11.6",
		"batch ingest progress",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
	if strings.Contains(got, "repo_id=") || strings.Contains(got, "artifact_id=") {
		t.Fatalf("compactProcessLogLine() unexpectedly kept verbose identity keys in compact output: %q", got)
	}
	for _, unwanted := range []string{"13/19", "fail=2", "run=4", "total=19"} {
		if strings.Contains(got, unwanted) {
			t.Fatalf("compactProcessLogLine() unexpectedly kept %q in %q", unwanted, got)
		}
	}
}

// TestCompactProcessLogLine_NodeCompletionPromotesCounts verifies fresh node-completion logs surface progress counts in compact mode.
func TestCompactProcessLogLine_NodeCompletionPromotesCounts(t *testing.T) {
	t.Parallel()

	raw := `2026-03-25T20:07:06-07:00 INFO inspect-04: embedding node completed artifact_id=github.com/charmbracelet/fang artifact_ref=github.com/charmbracelet/fang@main run_id=inspect-20260326T030638Z node_type=project node_id=project:github.com/charmbracelet/fang source=embedded completed=60 total=60`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"INFO",
		"inspect-04",
		"fang",
		"embedding node completed",
		"source=embedded",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
	for _, unwanted := range []string{"60/60", "done=60", "total=60"} {
		if strings.Contains(got, unwanted) {
			t.Fatalf("compactProcessLogLine() unexpectedly kept %q in %q", unwanted, got)
		}
	}
}

// TestRenderInspectProgressDescription verifies the process sidebar renders one compact progress bar, count, ETA, and message.
func TestRenderInspectProgressDescription(t *testing.T) {
	t.Parallel()

	startedAt := time.Date(2026, time.April, 11, 10, 0, 0, 0, time.UTC)
	updatedAt := startedAt.Add(5 * time.Minute)
	got := stripANSI(renderInspectProgressDescription(InspectInstance{
		StartedAt:       startedAt,
		UpdatedAt:       updatedAt,
		Progress:        5,
		Total:           10,
		ProgressMessage: "enrichment",
	}))
	for _, want := range []string{"5/10", "eta 5m", "enrichment"} {
		if !strings.Contains(got, want) {
			t.Fatalf("renderInspectProgressDescription() missing %q in %q", want, got)
		}
	}
}

// TestCompactProcessLogLine_EmbeddingRunSummaryKeepsOutcomeCounts verifies compact mode preserves the full embeddings-only outcome summary.
func TestCompactProcessLogLine_EmbeddingRunSummaryKeepsOutcomeCounts(t *testing.T) {
	t.Parallel()

	raw := `2026-03-25T20:07:06-07:00 INFO inspect-04: embedding run completed artifact_id=github.com/charmbracelet/fang artifact_ref=github.com/charmbracelet/fang@main run_id=inspect-20260326T030638Z ingest_snapshot=1 enrichment_targets=60 embedded=59 enrichment_reused=0 reembedded=0 skipped=1`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"INFO",
		"inspect-04",
		"fang",
		"embedding run completed",
		"targets=60",
		"embedded=59",
		"reused=0",
		"reembedded=0",
		"skipped=1",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
}

// TestCompactProcessLogLine_EmbeddingRunSummaryIncludesCostMetadata verifies compact mode keeps the run-level cost and model summary visible.
func TestCompactProcessLogLine_EmbeddingRunSummaryIncludesCostMetadata(t *testing.T) {
	t.Parallel()

	raw := `2026-03-31T20:17:06-07:00 INFO inspect-05: embedding run completed artifact_id=github.com/google/uuid artifact_ref=github.com/google/uuid@master run_id=inspect-20260331T201706Z ingest_snapshot=1 enrichment_targets=175 embedded=174 enrichment_reused=0 reembedded=0 skipped=1 embedding_provider_type=openai embedding_model_reported=text-embedding-3-small embedding_cost_source=computed estimated_cost_usd=0.0123 usage_total_tokens=4321`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"INFO",
		"inspect-05",
		"uuid",
		"embedding run completed",
		"embedding_provider=openai",
		"embedding_model=text-embedding-3-small",
		"estimated=0.0123",
		"tokens=4321",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
}

// TestCompactProcessLogLine_EmbeddingRunSummaryPromotesCostMetadata verifies compact mode surfaces a short run-level cost summary.
func TestCompactProcessLogLine_EmbeddingRunSummaryPromotesCostMetadata(t *testing.T) {
	t.Parallel()

	raw := `2026-03-31T20:17:06-07:00 INFO inspect-05: embedding run completed artifact_id=github.com/evanmschultz/hylla artifact_ref=github.com/evanmschultz/hylla@main run_id=inspect-20260331T031706Z ingest_snapshot=8 enrichment_targets=175 embedding_calls=19 estimated_cost_usd=0.00012764 provider_reported_cost_usd=0.00012001 usage_total_tokens=6382 embedding_provider_type=openai embedding_model_reported=text-embedding-3-small embedding_cost_source=computed pricing_version=2026-03-31`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"INFO",
		"inspect-05",
		"hylla",
		"embedding run completed",
		"embedding=19",
		"estimated=0.000128",
		"provider_cost=0.00012",
		"tokens=6382",
		"embedding_provider=openai",
		"embedding_model=text-embedding-3-small",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
}

// TestCompactProcessLogLine_EnrichmentRunSummaryPromotesSummaryAndEmbeddingCostMetadata verifies compact mode surfaces both provider/model lanes for full enrichment runs.
func TestCompactProcessLogLine_EnrichmentRunSummaryPromotesSummaryAndEmbeddingCostMetadata(t *testing.T) {
	t.Parallel()

	raw := `2026-03-31T20:17:06-07:00 INFO inspect-05: enrichment run completed artifact_id=github.com/google/uuid artifact_ref=github.com/google/uuid@master run_id=inspect-20260326T031706Z ingest_snapshot=1 enrichment_targets=175 summarized=140 enrichment_reused=20 degraded=15 summary_calls=140 embedding_calls=175 estimated_cost_usd=0.012345 provider_reported_cost_usd=0.011111 usage_total_tokens=24000 summary_provider_type=openrouter summary_model_reported=gpt-5.4-mini embedding_provider_type=openai embedding_model_reported=text-embedding-3-small summary_cost_source=provider_response embedding_cost_source=computed`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"enrichment run completed",
		"summary=140",
		"embedding=175",
		"estimated=0.012345",
		"provider_cost=0.011111",
		"tokens=24000",
		"summary_provider=openrouter",
		"summary_model=gpt-5.4-mini",
		"embedding_provider=openai",
		"embedding_model=text-embedding-3-small",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
}

// TestCompactProcessLogLine_EmbeddingRunSummaryTrimsVerboseProvenance verifies compact mode drops verbose provenance-only fields.
func TestCompactProcessLogLine_EmbeddingRunSummaryTrimsVerboseProvenance(t *testing.T) {
	t.Parallel()

	raw := `2026-03-31T20:17:06-07:00 INFO inspect-05: embedding run completed artifact_id=github.com/evanmschultz/hylla artifact_ref=github.com/evanmschultz/hylla@main run_id=inspect-20260331T031706Z ingest_snapshot=8 enrichment_targets=175 embedding_calls=19 embedding_provider_type=openai embedding_provider_ref=openai/default embedding_model_reported=text-embedding-3-small embedding_cost_source=computed embedding_pricing_mode=catalog pricing_version=2026-03-31 estimated_cost_usd=0.00012764`
	got := compactProcessLogLine(raw)
	for _, want := range []string{"embedding_provider=openai", "estimated=0.000128"} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
	for _, unwanted := range []string{"embedding_provider_ref=", "embedding_pricing_mode=", "pricing_version=", "embedding_cost_source="} {
		if strings.Contains(got, unwanted) {
			t.Fatalf("compactProcessLogLine() unexpectedly kept %q in %q", unwanted, got)
		}
	}
}

// TestCompactProcessLogLine_StructuralScopeSummaryKeepsSplitCounts verifies compact mode preserves structural scope counts.
func TestCompactProcessLogLine_StructuralScopeSummaryKeepsSplitCounts(t *testing.T) {
	t.Parallel()

	raw := `2026-03-28T12:00:00-07:00 INFO inspect-07: structural scope ready artifact_ref=github.com/evanmschultz/hylla@main run_id=inspect-20260328T120000Z metadata_touched=5215 rows_reopened=1481 metadata_only=3734 definition_changed=59`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"INFO",
		"inspect-07",
		"hylla",
		"structural scope ready",
		"touched=5215",
		"reopened=1481",
		"metadata=3734",
		"changed=59",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
}

// TestCompactProcessLogLine_EnrichmentRunSummaryKeepsOutcomeCounts verifies compact mode preserves the full enrichment outcome summary.
func TestCompactProcessLogLine_EnrichmentRunSummaryKeepsOutcomeCounts(t *testing.T) {
	t.Parallel()

	raw := `2026-03-25T20:17:06-07:00 INFO inspect-05: enrichment run completed artifact_id=github.com/google/uuid artifact_ref=github.com/google/uuid@master run_id=inspect-20260326T031706Z ingest_snapshot=1 enrichment_targets=175 summarized=140 enrichment_reused=20 degraded=15`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"INFO",
		"inspect-05",
		"uuid",
		"enrichment run completed",
		"targets=175",
		"summarized=140",
		"reused=20",
		"degraded=15",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
}

// TestCompactProcessLogLine_EnrichmentRunSummaryIncludesProviderMetadata verifies compact mode keeps summary and embedding provenance visible on run completion.
func TestCompactProcessLogLine_EnrichmentRunSummaryIncludesProviderMetadata(t *testing.T) {
	t.Parallel()

	raw := `2026-03-31T20:17:06-07:00 INFO inspect-05: enrichment run completed artifact_id=github.com/google/uuid artifact_ref=github.com/google/uuid@master run_id=inspect-20260331T201706Z ingest_snapshot=1 enrichment_targets=175 summarized=140 enrichment_reused=20 degraded=15 summary_provider_type=openai summary_model_reported=gpt-4.1-mini summary_cost_source=provider_response embedding_provider_type=openai embedding_model_reported=text-embedding-3-small embedding_cost_source=computed estimated_cost_usd=0.0456 provider_reported_cost_usd=0.044 usage_total_tokens=9876`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"INFO",
		"inspect-05",
		"uuid",
		"enrichment run completed",
		"summary_provider=openai",
		"summary_model=gpt-4.1-mini",
		"embedding_provider=openai",
		"embedding_model=text-embedding-3-small",
		"estimated=0.0456",
		"provider_cost=0.044",
		"tokens=9876",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
}

// TestCompactProcessLogLine_EnrichmentRunSummaryTrimsVerboseProvenance verifies compact mode drops verbose provider refs and pricing metadata.
func TestCompactProcessLogLine_EnrichmentRunSummaryTrimsVerboseProvenance(t *testing.T) {
	t.Parallel()

	raw := `2026-03-31T20:17:06-07:00 INFO inspect-05: enrichment run completed artifact_id=github.com/google/uuid artifact_ref=github.com/google/uuid@master run_id=inspect-20260331T201706Z ingest_snapshot=1 enrichment_targets=175 summarized=140 enrichment_reused=20 degraded=15 summary_provider_type=openai summary_provider_ref=openai/chat summary_model_reported=gpt-4.1-mini summary_cost_source=provider_response summary_pricing_mode=provider_response embedding_provider_type=openai embedding_provider_ref=openai/default embedding_model_reported=text-embedding-3-small embedding_cost_source=computed embedding_pricing_mode=catalog estimated_cost_usd=0.0456 provider_reported_cost_usd=0.044 usage_total_tokens=9876`
	got := compactProcessLogLine(raw)
	for _, want := range []string{"summary_provider=openai", "embedding_provider=openai", "estimated=0.0456"} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
	for _, unwanted := range []string{"summary_provider_ref=", "summary_pricing_mode=", "embedding_provider_ref=", "embedding_pricing_mode=", "summary_cost_source=", "embedding_cost_source="} {
		if strings.Contains(got, unwanted) {
			t.Fatalf("compactProcessLogLine() unexpectedly kept %q in %q", unwanted, got)
		}
	}
}

// TestCompactProcessLogLine_LLMCallCompletionStaysShort verifies hot-path llm-call rows keep only the smallest useful compact metadata.
func TestCompactProcessLogLine_LLMCallCompletionStaysShort(t *testing.T) {
	t.Parallel()

	raw := `2026-03-31T20:17:06-07:00 INFO inspect-05: llm call completed artifact_id=github.com/google/uuid artifact_ref=github.com/google/uuid@master run_id=inspect-20260331T201706Z operation=embedding provider_type=openai provider_ref=openai/default model_reported=text-embedding-3-small cost_source=computed pricing_version=2026-03-31 estimated_cost_usd=0.00012764 usage_total_tokens=6382 usage_input_tokens=6000 usage_output_tokens=0`
	got := compactProcessLogLine(raw)
	for _, want := range []string{"llm call completed", "provider=openai", "model=text-embedding-3-small", "estimated=0.000128", "tokens=6382"} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
	for _, unwanted := range []string{"provider_ref=", "cost_source=", "pricing_version=", "usage_input_tokens=", "usage_output_tokens="} {
		if strings.Contains(got, unwanted) {
			t.Fatalf("compactProcessLogLine() unexpectedly kept %q in %q", unwanted, got)
		}
	}
}

// TestCompactProcessLogLine_QuotedErrorPreserved verifies compact mode preserves quoted multi-word values.
func TestCompactProcessLogLine_QuotedErrorPreserved(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:20-07:00 ERRO inspect-01: batch child failed artifact_id=github.com/charmbracelet/x/ansi child_id=inspect-19 err="package load errors: pattern ./... directory prefix . does not contain modules"`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"ERRO",
		"child=inspect-19",
		"inspect-19",
		"package load errors: pattern ./...",
		"x/ansi",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
	if strings.Contains(got, "child_id=") {
		t.Fatalf("expected promoted child identity to avoid trailing metadata duplication, got %q", got)
	}
}

// TestCompactProcessLogLine_MCPMetadata verifies compact mode surfaces MCP-specific metadata.
func TestCompactProcessLogLine_MCPMetadata(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:07-07:00 INFO mcp-01: mcp http request source_id=github.com/evanmschultz/hylla method=POST path=/mcp status=200 rpc_method=tools/list id=2`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"INFO",
		"mcp-01",
		"hylla",
		"mcp http request",
		"method=POST",
		"path=/mcp",
		"status=200",
		"rpc_method=tools/list",
		"id=2",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
}

// TestCompactProcessLogLine_GoplsExitedNilErrorHidden verifies compact mode hides the noisy nil error on clean gopls shutdown.
func TestCompactProcessLogLine_GoplsExitedNilErrorHidden(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:07-07:00 DEBU inspect-01: gopls exited artifact_id=github.com/evanmschultz/hylla-fixture-go err=<nil>`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"DEBU",
		"inspect-01",
		"hylla-fixture-go",
		"gopls exited",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
	if strings.Contains(got, "err=<nil>") {
		t.Fatalf("expected compact gopls exit line to hide err=<nil>, got %q", got)
	}
}

// TestCompactProcessLogLine_GoplsShutdownWriteBrokenPipeDeEmphasized verifies expected shutdown broken-pipe noise stays visible without error styling.
func TestCompactProcessLogLine_GoplsShutdownWriteBrokenPipeDeEmphasized(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:07-07:00 DEBU inspect-01: gopls request write failed artifact_id=github.com/evanmschultz/hylla-fixture-go method=shutdown stderr_log=/tmp/gopls-stderr.log err="write |1: broken pipe"`
	got := compactProcessLogLine(raw)
	if !isExpectedCompactGoplsShutdownNoise(mustParseCompactProcessLogEntry(t, raw)) {
		t.Fatalf("expected shutdown-write broken-pipe gopls line to classify as expected noise")
	}
	for _, want := range []string{"DEBU", "inspect-01", "hylla-fixture-go", "gopls request write failed", "method=shutdown", "write |1: broken pipe"} {
		if !strings.Contains(got, want) {
			t.Fatalf("expected compact gopls shutdown-write line to preserve %q, got %q", want, got)
		}
	}
	if strings.Contains(got, "stderr_log=") {
		t.Fatalf("expected compact gopls shutdown-write line to drop stderr_log path noise, got %q", got)
	}
}

// TestCompactProcessLogLine_GoplsShutdownRequestedDeEmphasized verifies the initial shutdown request line is treated as benign teardown noise even without err metadata.
func TestCompactProcessLogLine_GoplsShutdownRequestedDeEmphasized(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:06-07:00 DEBU inspect-01: gopls shutdown requested artifact_id=github.com/evanmschultz/hylla-fixture-go stderr_log=/tmp/gopls-stderr.log`
	got := compactProcessLogLine(raw)
	if !isExpectedCompactGoplsShutdownNoise(mustParseCompactProcessLogEntry(t, raw)) {
		t.Fatalf("expected shutdown-requested gopls line to classify as expected noise")
	}
	for _, want := range []string{"DEBU", "inspect-01", "hylla-fixture-go", "gopls shutdown requested"} {
		if !strings.Contains(got, want) {
			t.Fatalf("expected compact gopls shutdown-requested line to preserve %q, got %q", want, got)
		}
	}
	if strings.Contains(got, "stderr_log=") {
		t.Fatalf("expected compact gopls shutdown-requested line to drop stderr_log path noise, got %q", got)
	}
}

// TestCompactProcessLogLine_GoplsExitNotificationBrokenPipeDeEmphasized verifies expected exit-notification broken-pipe noise stays visible without error styling.
func TestCompactProcessLogLine_GoplsExitNotificationBrokenPipeDeEmphasized(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:08-07:00 DEBU inspect-01: gopls notification write failed artifact_id=github.com/evanmschultz/hylla-fixture-go method=exit err="write |1: broken pipe"`
	got := compactProcessLogLine(raw)
	if !isExpectedCompactGoplsShutdownNoise(mustParseCompactProcessLogEntry(t, raw)) {
		t.Fatalf("expected exit-notification broken-pipe gopls line to classify as expected noise")
	}
	for _, want := range []string{"DEBU", "inspect-01", "hylla-fixture-go", "gopls notification write failed", "method=exit", "write |1: broken pipe"} {
		if !strings.Contains(got, want) {
			t.Fatalf("expected compact gopls exit-write line to preserve %q, got %q", want, got)
		}
	}
}

// TestCompactProcessLogLine_GoplsExitedKilledDeEmphasized verifies expected killed-after-shutdown noise stays visible without error styling.
func TestCompactProcessLogLine_GoplsExitedKilledDeEmphasized(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:09-07:00 DEBU inspect-01: gopls exited artifact_id=github.com/evanmschultz/hylla-fixture-go err="signal: killed"`
	got := compactProcessLogLine(raw)
	if !isExpectedCompactGoplsShutdownNoise(mustParseCompactProcessLogEntry(t, raw)) {
		t.Fatalf("expected killed gopls shutdown line to classify as expected noise")
	}
	for _, want := range []string{"DEBU", "inspect-01", "hylla-fixture-go", "gopls exited", "signal: killed"} {
		if !strings.Contains(got, want) {
			t.Fatalf("expected compact gopls killed-exit line to preserve %q, got %q", want, got)
		}
	}
}

// TestCompactProcessLogLine_GoplsUnexpectedExitKeepsErrorStyling verifies non-routine gopls exit errors still render as errors.
func TestCompactProcessLogLine_GoplsUnexpectedExitKeepsErrorStyling(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:10-07:00 DEBU inspect-01: gopls exited artifact_id=github.com/evanmschultz/hylla-fixture-go err="unexpected EOF"`
	got := compactProcessLogLine(raw)
	if isExpectedCompactGoplsShutdownNoise(mustParseCompactProcessLogEntry(t, raw)) {
		t.Fatalf("expected unexpected gopls exit error to avoid expected-noise classification")
	}
	for _, want := range []string{"DEBU", "inspect-01", "hylla-fixture-go", "gopls exited", "unexpected EOF"} {
		if !strings.Contains(got, want) {
			t.Fatalf("expected unexpected gopls exit line to preserve %q, got %q", want, got)
		}
	}
}

// mustParseCompactProcessLogEntry parses a compact process-log entry or fails the test.
func mustParseCompactProcessLogEntry(t *testing.T, raw string) compactProcessLogEntry {
	t.Helper()

	entry, ok := parseCompactProcessLogLine(raw)
	if !ok {
		t.Fatalf("expected compact process log line to parse: %q", raw)
	}
	return entry
}

// TestCompactProcessLogLine_IngestIdentityAndSourceTarget verifies ingest compact mode prefers artifact/ref identity and tail-preserved source metadata.
func TestCompactProcessLogLine_IngestIdentityAndSourceTarget(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:07-07:00 INFO inspect-01: branch copied selected_ref=v0.5.0 source=github.com/evanmschultz/hylla-fixture-go@main target=github.com/evanmschultz/hylla-fixture-go@fixture/branch-scope source_id=github.com/evanmschultz/hylla-fixture-go artifact_id=github.com/evanmschultz/hylla-fixture-go run_id=inspect-20260317T203017Z`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"INFO",
		"inspect-01",
		"hylla-fixture-go",
		"v0.5.0",
		"source=hylla-fixture-go@main",
		"target=hylla-fixture-go@fixture/branch-scope",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
	if strings.Contains(got, "github.com/evan") {
		t.Fatalf("expected compact ingest line to trim path heads, got %q", got)
	}
	if strings.Contains(got, "selected_ref=") {
		t.Fatalf("expected promoted selected ref to avoid trailing metadata duplication, got %q", got)
	}
	if strings.Contains(got, "run=") || strings.Contains(got, "run_id=") {
		t.Fatalf("expected routine branch-copy lines to avoid noisy run identity in compact mode, got %q", got)
	}
}

// TestCompactProcessLogLine_DeepArtifactRetainsRepoRoot verifies deeper multi-module labels keep the repo-root segment.
func TestCompactProcessLogLine_DeepArtifactRetainsRepoRoot(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:07-07:00 INFO inspect-08: batch child started artifact_id=github.com/charmbracelet/x/exp/open version=exp/open/v0.1.1`
	got := compactProcessLogLine(raw)
	if !strings.Contains(got, "x/exp/open") {
		t.Fatalf("expected deep artifact label to retain repo root segment, got %q", got)
	}
	if strings.Contains(got, "github.com/charmbracelet") {
		t.Fatalf("expected deep artifact label to remain compact, got %q", got)
	}
}

// TestCompactProcessLogLine_DeepScopedRefRetainsArtifact verifies long scoped refs keep the artifact prefix.
func TestCompactProcessLogLine_DeepScopedRefRetainsArtifact(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:07-07:00 INFO inspect-08: branch copied source=github.com/charmbracelet/x/exp/open@feature/very-long-branch target=github.com/charmbracelet/x/exp/open@feature/another-very-long-branch artifact_id=github.com/charmbracelet/x/exp/open version=exp/open/v0.1.1`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"x/exp/open",
		"source=x/exp/open@feature/very-long-branch",
		"target=x/exp/open@feature/another-very-long-branch",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
}

// TestCompactProcessLogLine_RunIdentityNotDuplicated verifies promoted run identity is not repeated in compact metadata.
func TestCompactProcessLogLine_RunIdentityNotDuplicated(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:07-07:00 INFO inspect-01: ingest run completed run_id=inspect-20260317T203017Z artifact_id=github.com/evanmschultz/hylla-fixture-go selected_ref=v0.5.0`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"hylla-fixture-go",
		"v0.5.0",
		"run=inspect-2026031...",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing %q in %q", want, got)
		}
	}
	if strings.Contains(got, "run_id=") {
		t.Fatalf("expected promoted run identity to avoid trailing metadata duplication, got %q", got)
	}
}

// TestCompactProcessLogLine_ExtraMetadataRetained verifies compact mode keeps bounded unknown structured fields.
func TestCompactProcessLogLine_ExtraMetadataRetained(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:07-07:00 INFO mcp-01: mcp http request source_id=github.com/evanmschultz/hylla remote=127.0.0.1:55231 user_agent=Go-http-client/1.1 listen_addr=127.0.0.1:7389`
	got := compactProcessLogLine(raw)
	for _, want := range []string{
		"remote=127.0.0.1:55231",
		"user_agent=Go-http-client/1.1",
		"listen_addr=127.0.0.1:7389",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("compactProcessLogLine() missing extra metadata %q in %q", want, got)
		}
	}
}

// TestProcessLogCompactStyles_ReuseRawPalette verifies compact mode reuses the same semantic palette as raw process logs.
func TestProcessLogCompactStyles_ReuseRawPalette(t *testing.T) {
	t.Parallel()

	for _, tc := range []struct {
		name string
		got  string
		want string
	}{
		{
			name: "artifact",
			got:  processLogArtifactStyle().Render("artifact"),
			want: logStyles.Values["artifact_id"].Render("artifact"),
		},
		{
			name: "ref",
			got:  processLogRefStyle().Render("ref"),
			want: logStyles.Values["selected_ref"].Render("ref"),
		},
		{
			name: "run",
			got:  processLogRunStyle().Render("run"),
			want: logStyles.Values["run_id"].Render("run"),
		},
		{
			name: "source-key",
			got:  processLogMetaKeyStyle("source").Render("source"),
			want: logStyles.Keys["source"].Render("source"),
		},
		{
			name: "level-info",
			got:  processLogLevelStyle("INFO").Render("INFO"),
			want: logStyles.Levels[log.InfoLevel].SetString("INFO").Render("INFO"),
		},
		{
			name: "prefix",
			got:  processLogPrefixStyle().Render("inspect-01"),
			want: logStyles.Prefix.Render("inspect-01"),
		},
		{
			name: "status-value",
			got:  processLogMetaValueStyle("status").Render("200"),
			want: logStyles.Values["status"].Render("200"),
		},
	} {
		if tc.got != tc.want {
			t.Fatalf("%s compact style mismatch: got %q want %q", tc.name, tc.got, tc.want)
		}
	}
}

// TestCompactProcessLogLine_ExtraPathMetadataPreservesTail verifies unknown path-like metadata still keeps the useful suffix.
func TestCompactProcessLogLine_ExtraPathMetadataPreservesTail(t *testing.T) {
	t.Parallel()

	raw := `2026-03-13T18:43:07-07:00 INFO inspect-01: cache prepared artifact_id=github.com/charmbracelet/x/ansi cache_file=/Users/evanschultz/Library/Caches/hylla/process-logs/inspect-01.log`
	got := compactProcessLogLine(raw)
	if !strings.Contains(got, "cache_file=.../process-logs/inspect-01.log") {
		t.Fatalf("expected unknown path-like metadata to preserve the suffix, got %q", got)
	}
	if strings.Contains(got, "cache_file=/Users/evanschultz") {
		t.Fatalf("expected unknown path-like metadata to avoid the full path head, got %q", got)
	}
}

// TestCompactProcessLogLine_UnstructuredPreservesStyling verifies compact fallback keeps existing ANSI styling for unmatched lines.
func TestCompactProcessLogLine_UnstructuredPreservesStyling(t *testing.T) {
	t.Parallel()

	raw := "\x1b[31mplain unmatched line\x1b[0m"
	got := compactProcessLogLine(raw)
	if got != strings.TrimSpace(raw) {
		t.Fatalf("expected unmatched compact line to preserve raw styling, got %q want %q", got, raw)
	}
}

// TestShortCompactScopedRefWithLimit_PreservesBranchSignal verifies tight scoped refs still keep some branch discriminator.
func TestShortCompactScopedRefWithLimit_PreservesBranchSignal(t *testing.T) {
	t.Parallel()

	got := shortCompactScopedRefWithLimit("github.com/charmbracelet/x/extremely/deep/module/name@feature/another-very-long-branch-name", 22)
	if !strings.Contains(got, "@") {
		t.Fatalf("expected compact scoped ref to retain a branch separator, got %q", got)
	}
	if strings.HasSuffix(got, "@...") {
		t.Fatalf("expected compact scoped ref to preserve some branch signal, got %q", got)
	}
}

// TestChatScreen_ResizeLogViewport_ReflowsExistingContent verifies process logs render after sizing the viewport.
func TestChatScreen_ResizeLogViewport_ReflowsExistingContent(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{
			ID:     "mcp-01",
			Status: "running",
			Logs: &stubLogBuffer{
				content: `2026-03-13T18:43:07-07:00 INFO mcp-01: mcp http request source_id=github.com/evanmschultz/hylla method=POST path=/mcp status=200 rpc_method=tools/list id=2`,
			},
		},
	}

	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.syncProcessList()
	screen.selectProcess("mcp", "mcp-01")
	if got := strings.TrimSpace(stripANSI(screen.logView.View())); got != "" {
		t.Fatalf("expected zero-width viewport to remain empty before sizing, got %q", got)
	}

	screen.SetSize(120, 32)

	view := stripANSI(screen.logView.View())
	if !strings.Contains(view, "mcp http request") {
		t.Fatalf("expected viewport to reflow existing process logs after sizing, got %q", view)
	}
}

// TestChatScreen_ProcessLogsDisplayModeToggle verifies applying raw display mode updates the viewport.
func TestChatScreen_ProcessLogsDisplayModeToggle(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.inspectInstances = []InspectInstance{
		{
			ID:     "inspect-01",
			Status: "running",
			Logs: &stubLogBuffer{
				content: "2026-03-13T18:43:07-07:00 INFO inspect-01: batch ingest progress finished=13 failed=2 stopped=0 running=4 total=19 version=ansi/v0.11.6 repo_id=github.com/charmbracelet/x/ansi",
			},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("ingest", "inspect-01")

	if !strings.Contains(screen.logView.View(), "batch ingest progress") {
		t.Fatalf("expected compact viewport content, got %q", screen.logView.View())
	}
	if strings.Contains(screen.logView.View(), "13/19") {
		t.Fatalf("did not expect compact live count summary in viewport, got %q", screen.logView.View())
	}
	if strings.Contains(screen.logView.View(), "2026-03-13T18:43:07-07:00") {
		t.Fatalf("did not expect raw timestamp in compact view, got %q", screen.logView.View())
	}

	_, _ = screen.Update(modalResultMsg{ID: modalIDLogsFilterSettings, Confirmed: true, Choice: "logs-filter:toggle:display", Selection: 0})
	_, _ = screen.Update(modalResultMsg{ID: modalIDLogsFilterSettings, Confirmed: true, Choice: "logs-filter:apply"})

	if screen.logsDisplayMode != processLogDisplayRaw {
		t.Fatalf("display mode = %s, want raw", screen.logsDisplayMode.String())
	}
	if !strings.Contains(screen.logView.View(), "2026-03-13T18:43:07-07:00 INFO inspect-01") {
		t.Fatalf("expected raw viewport content after apply, got %q", screen.logView.View())
	}
}

// TestChatScreen_SelectProcessResizesLogViewport verifies process selection reapplies log viewport sizing.
func TestChatScreen_SelectProcessResizesLogViewport(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.inspectInstances = []InspectInstance{
		{
			ID:     "inspect-01",
			Status: "completed",
			Logs: &stubLogBuffer{
				content: `2026-03-31T20:17:06-07:00 INFO inspect-05: embedding run completed artifact_id=github.com/google/uuid artifact_ref=github.com/google/uuid@master run_id=inspect-20260331T201706Z embedding_calls=19 embedding_provider_type=openai embedding_model_reported=text-embedding-3-small estimated_cost_usd=0.0123 usage_total_tokens=4321`,
			},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(98, 26)
	screen.syncProcessList()
	screen.selectProcess("ingest", "inspect-01")

	if screen.logView.Width != screen.chatInnerWidth() {
		t.Fatalf("log view width = %d, want %d", screen.logView.Width, screen.chatInnerWidth())
	}
	if screen.logView.Height < 3 {
		t.Fatalf("log view height = %d, want >= 3", screen.logView.Height)
	}
}

// TestChatScreen_ProcessLogLinePicker verifies one filtered raw line can be opened in a modal.
func TestChatScreen_ProcessLogLinePicker(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.inspectInstances = []InspectInstance{
		{
			ID:     "inspect-01",
			Status: "running",
			Logs: &stubLogBuffer{
				content: strings.Join([]string{
					`2026-03-13T18:43:07-07:00 INFO inspect-01: batch ingest progress finished=13 failed=2 stopped=0 running=4 total=19 version=ansi/v0.11.6 repo_id=github.com/charmbracelet/x/ansi`,
					`2026-03-13T18:43:20-07:00 ERRO inspect-01: batch child failed child_id=inspect-19 version=x/ansi/v0.1.0 err="package load errors"`,
				}, "\n"),
			},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("ingest", "inspect-01")

	cmd := screen.handleModalResult(modalResultMsg{ID: modalIDLogsFilterSettings, Confirmed: true, Choice: "logs-filter:inspect-line", Selection: 0})
	if cmd == nil {
		t.Fatalf("expected line picker command")
	}
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok || open.modal == nil {
		t.Fatalf("expected openModalMsg with modal, got %T", msg)
	}
	if open.modal.id != modalIDProcessLogLinePicker {
		t.Fatalf("modal id = %q, want %q", open.modal.id, modalIDProcessLogLinePicker)
	}
	if strings.Contains(open.modal.options[0].Label, "\x1b[") {
		t.Fatalf("expected picker labels to remain searchable plain text, got %q", open.modal.options[0].Label)
	}

	cmd = screen.handleModalResult(modalResultMsg{ID: modalIDProcessLogLinePicker, Confirmed: true, Choice: "process-log-line:1"})
	if cmd == nil {
		t.Fatalf("expected detail modal command")
	}
	msg = cmd()
	open, ok = msg.(openModalMsg)
	if !ok || open.modal == nil {
		t.Fatalf("expected detail openModalMsg, got %T", msg)
	}
	if open.modal.id != modalIDProcessLogLineDetail {
		t.Fatalf("detail modal id = %q, want %q", open.modal.id, modalIDProcessLogLineDetail)
	}
	if !strings.Contains(strings.Join(open.modal.body, "\n"), "batch child failed") {
		t.Fatalf("expected raw line detail body, got %+v", open.modal.body)
	}
}

// TestChatScreen_ProcessLogLineDetailDismissReturnsPicker verifies closing detail returns to the picker.
func TestChatScreen_ProcessLogLineDetailDismissReturnsPicker(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.inspectInstances = []InspectInstance{
		{
			ID:     "inspect-01",
			Status: "running",
			Logs: &stubLogBuffer{
				content: `2026-03-13T18:43:20-07:00 ERRO inspect-01: batch child failed artifact_id=github.com/charmbracelet/x/ansi child_id=inspect-19 err="package load errors"`,
			},
		},
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.SetSize(120, 32)
	screen.syncProcessList()
	screen.selectProcess("ingest", "inspect-01")

	cmd := screen.handleModalResult(modalResultMsg{ID: modalIDProcessLogLineDetail, Confirmed: false})
	if cmd == nil {
		t.Fatalf("expected picker reopen command")
	}
	msg := cmd()
	open, ok := msg.(openModalMsg)
	if !ok || open.modal == nil {
		t.Fatalf("expected openModalMsg with modal, got %T", msg)
	}
	if open.modal.id != modalIDProcessLogLinePicker {
		t.Fatalf("modal id = %q, want %q", open.modal.id, modalIDProcessLogLinePicker)
	}
}

// TestWrapProcessLogLine_PreservesANSI verifies full-line inspection keeps ANSI styling intact.
func TestWrapProcessLogLine_PreservesANSI(t *testing.T) {
	t.Parallel()

	line := "2026-03-13T18:43:20-07:00 \x1b[1;38;5;204mERRO\x1b[0m inspect-01: failed err=\x1b[1;38;5;204mbroken\x1b[0m"
	lines := wrapProcessLogLine(line, 32)
	joined := strings.Join(lines, "\n")
	if !strings.Contains(joined, "\x1b[") {
		t.Fatalf("expected ANSI sequences to be preserved, got %q", joined)
	}
	if !strings.Contains(joined, "ERRO") || !strings.Contains(joined, "broken") {
		t.Fatalf("expected wrapped line content, got %q", joined)
	}
}

// TestModal_ProcessLogsFilterKeys verifies logs filter modal space/enter/esc semantics.
func TestModal_ProcessLogsFilterKeys(t *testing.T) {
	t.Parallel()
	modal := newMenuModalWithSelection(
		"Process log filters",
		[]string{"Toggle display mode, match mode, and visible log levels."},
		[]modalOption{
			{Label: "Display: compact", Value: "logs-filter:toggle:display"},
			{Label: "Match mode: substring", Value: "logs-filter:toggle:mode"},
			{Label: "INFO level: on", Value: "logs-filter:toggle:info"},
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
	if !result.Confirmed || !result.KeepOpen || result.Choice != "logs-filter:toggle:mode" || result.Selection != 1 {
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

// TestModal_ExplorerSettingsKeys verifies explorer settings use space to keep toggling and enter to apply/close.
func TestModal_ExplorerSettingsKeys(t *testing.T) {
	t.Parallel()

	modal := newMenuModalWithSelection(
		"Explorer settings",
		[]string{"Switch graph scope and search mode without leaving the workspace."},
		[]modalOption{
			{Label: "Search mode: keyword", Value: "explorer-settings:toggle:search-mode"},
			{Label: "Graph scope: local", Value: "explorer-settings:toggle:graph-scope"},
			{Label: "Done", Value: "explorer-settings:done"},
		},
		modalIDExplorerSettings,
		1,
	)
	if modal == nil {
		t.Fatalf("expected modal")
	}

	_, cmd := modal.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune{' '}})
	if cmd == nil {
		t.Fatalf("expected space command")
	}
	msg := cmd()
	result, ok := msg.(modalResultMsg)
	if !ok {
		t.Fatalf("expected modalResultMsg, got %T", msg)
	}
	if !result.Confirmed || !result.KeepOpen || result.Choice != "explorer-settings:toggle:graph-scope" || result.Selection != 1 {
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
	if !result.Confirmed || result.KeepOpen || result.Choice != "explorer-settings:toggle:graph-scope" {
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

	_, _ = screen.Update(modalResultMsg{ID: modalIDLogsFilterSettings, Confirmed: true, Choice: "logs-filter:reset", Selection: 9})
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
	var foundExplorer bool
	var foundGraphDefault bool
	var foundGraphCustom bool
	var foundGuide bool
	for _, option := range modal.options {
		if option.Value == "manage:chat:new:graph-explorer" && option.Label != "Open graph explorer" {
			t.Fatalf("explorer label = %q, want open graph explorer", option.Label)
		}
		switch option.Value {
		case "manage:chat:new:graph-explorer":
			foundExplorer = true
		case "manage:chat:new:graph-default":
			foundGraphDefault = true
		case "manage:chat:new:graph-custom":
			foundGraphCustom = true
		case "manage:chat:new:getting-started":
			foundGuide = true
		}
	}
	if !foundExplorer || !foundGraphDefault || !foundGraphCustom || !foundGuide {
		t.Fatalf("expected create chat actions in manage chats modal")
	}
}

// TestChatScreen_ManageChatsCreateExplorerCmd verifies explorer creation routes to the app shell.
func TestChatScreen_ManageChatsCreateExplorerCmd(t *testing.T) {
	t.Parallel()
	screen := newChatScreen(newStubServiceForTUI(t), newChatStore()).(*chatScreen)
	cmd := screen.handleManageChoice("manage:chat:new:graph-explorer")
	if cmd == nil {
		t.Fatalf("expected create explorer command")
	}
	msg := cmd()
	createMsg, ok := msg.(createWorkspaceChatMsg)
	if !ok {
		t.Fatalf("expected createWorkspaceChatMsg, got %T", msg)
	}
	if createMsg.Kind != chatKindGraphExplorer || createMsg.Custom {
		t.Fatalf("unexpected explorer create payload: %#v", createMsg)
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

// TestMarkdownRenderer_Render_EmptyMarkdown verifies blank markdown short-circuits without allocating one renderer.
func TestMarkdownRenderer_Render_EmptyMarkdown(t *testing.T) {
	t.Parallel()

	var renderer markdownRenderer
	if got := renderer.render("   \n\t", 80); got != "" {
		t.Fatalf("render() = %q, want empty string", got)
	}
	if renderer.renderer != nil {
		t.Fatalf("expected no cached renderer for blank markdown")
	}
}

// TestMarkdownRenderer_Render_CachesByWidth verifies renderer reuse for stable widths and rebuilds on wrap-width changes.
func TestMarkdownRenderer_Render_CachesByWidth(t *testing.T) {
	t.Parallel()

	var renderer markdownRenderer
	first := ansi.Strip(renderer.render("# Hello\n\n```go\nfmt.Println(\"hi\")\n```", 10))
	if !strings.Contains(first, "Hello") || !strings.Contains(first, "fmt.Println") {
		t.Fatalf("expected rendered markdown content, got %q", first)
	}
	if renderer.width != 24 {
		t.Fatalf("renderer width = %d, want min wrap width 24", renderer.width)
	}
	initial := renderer.renderer
	if initial == nil {
		t.Fatalf("expected cached renderer after first render")
	}

	_ = renderer.render("**again**", 10)
	if renderer.renderer != initial {
		t.Fatalf("expected renderer reuse for unchanged wrap width")
	}

	_ = renderer.render("**again**", 48)
	if renderer.renderer == initial {
		t.Fatalf("expected renderer rebuild for changed wrap width")
	}
}

// TestMarkdownScreen_Render_RendersCodeBlocks verifies markdown screens render fenced code blocks through the shared renderer.
func TestMarkdownScreen_Render_RendersCodeBlocks(t *testing.T) {
	t.Parallel()

	screen := newMarkdownScreen(screenReadme, "Title", "# Hello\n\n```go\nfmt.Println(\"hi\")\n```").(*markdownScreen)
	screen.SetSize(90, 24)

	view := ansi.Strip(screen.View())
	if !strings.Contains(view, "Hello") {
		t.Fatalf("expected rendered markdown heading, got %q", view)
	}
	if !strings.Contains(view, "fmt.Println") {
		t.Fatalf("expected rendered markdown code block, got %q", view)
	}
}

// TestChatScreen_RenderSession_UsesSharedMarkdownRenderer verifies chat transcript rendering still formats markdown content after the renderer refactor.
func TestChatScreen_RenderSession_UsesSharedMarkdownRenderer(t *testing.T) {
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
		Messages: []chatMessage{
			{Role: "user", Content: "show me code"},
			{Role: "assistant", Content: "```go\nfmt.Println(\"hi\")\n```"},
			{Role: "progress", Content: "planning tool actions"},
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

	view := ansi.Strip(session.Viewport.View())
	if !strings.Contains(view, "You:") {
		t.Fatalf("expected user label in rendered session, got %q", view)
	}
	if !strings.Contains(view, "Assistant:") || !strings.Contains(view, "fmt.Println") {
		t.Fatalf("expected assistant markdown content in rendered session, got %q", view)
	}
	if !strings.Contains(view, "Planner:") {
		t.Fatalf("expected planner label in rendered session, got %q", view)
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
