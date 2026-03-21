// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"
	"strings"

	"github.com/charmbracelet/bubbles/help"
	"github.com/charmbracelet/bubbles/key"
)

// helpKeyMap adapts key bindings for the bubbles help model.
type helpKeyMap struct {
	bindings []key.Binding
}

// ShortHelp returns the single-line help bindings.
func (h helpKeyMap) ShortHelp() []key.Binding {
	return h.bindings
}

// FullHelp returns the full help bindings.
func (h helpKeyMap) FullHelp() [][]key.Binding {
	return [][]key.Binding{h.bindings}
}

// renderHelpLine builds a one-line help string using Charm defaults.
func renderHelpLine(width int, bindings ...key.Binding) string {
	normalized := dedupeHelpBindings(withHelpBinding(bindings...))
	if len(normalized) == 0 {
		return ""
	}
	model := help.New()
	if width > 0 {
		model.Width = width
	}
	return strings.TrimSpace(model.View(helpKeyMap{bindings: normalized}))
}

// newShortcutModal builds a context-aware shortcuts modal for the active screen.
func newShortcutModal(active screen) *modal {
	body := []string{"Detailed keyboard shortcuts for this screen:"}
	for _, section := range helpSectionsForScreen(active) {
		bindings := dedupeHelpBindings(withHelpBinding(section.bindings...))
		if len(bindings) == 0 {
			continue
		}
		body = append(body, "")
		if title := strings.TrimSpace(section.title); title != "" {
			body = append(body, title)
		}
		for _, binding := range bindings {
			info := binding.Help()
			keys := strings.TrimSpace(info.Key)
			desc := strings.TrimSpace(info.Desc)
			if keys == "" || desc == "" {
				continue
			}
			body = append(body, fmt.Sprintf("- %s: %s", keys, desc))
		}
	}
	body = append(body, "", "Press enter or esc to close.")
	return newErrorModal("Keyboard shortcuts", body, "shortcuts")
}

// canOpenShortcutModal reports whether '?' should trigger the shortcuts modal.
func canOpenShortcutModal(active screen) bool {
	chat, ok := active.(*chatScreen)
	if !ok {
		return true
	}
	return chat.focus != chatFocusInput
}

// helpSection groups related shortcuts for the modal view.
type helpSection struct {
	title    string
	bindings []key.Binding
}

// helpSectionsForScreen returns detailed shortcut groups for the active screen.
func helpSectionsForScreen(active screen) []helpSection {
	switch current := active.(type) {
	case *chatScreen:
		withWorkspaceLogs := func(bindings ...key.Binding) []key.Binding {
			return helpBindingsWithWorkspaceLogs(current, bindings...)
		}
		if current.view == workspaceViewProcessLogs {
			return []helpSection{
				{
					title:    "Chats pane",
					bindings: withWorkspaceLogs(keyUpDownMove, keyEnterSelect, keyLogsFilter, keyLogsOptions, keyLogsCopy, keyManage, keyKill, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit),
				},
				{
					title:    "Processes pane",
					bindings: withWorkspaceLogs(keyUpDownMove, keyEnterSelect, keyLogsFilter, keyLogsOptions, keyLogsCopy, keyManage, keyKill, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit),
				},
				{
					title:    "Process logs",
					bindings: withWorkspaceLogs(keyUpDownScroll, keyLogsFilter, keyLogsOptions, keyLogsCopy, keyManage, keyKill, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit),
				},
			}
		}
		if session := current.store.activeSession(); session != nil && session.Kind == chatKindGraphExplorer {
			return []helpSection{
				{
					title:    "Sidebar",
					bindings: withWorkspaceLogs(keyUpDownMove, keyEnterSelect, keyManage, keyKill, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit),
				},
				{
					title:    "Explorer list",
					bindings: withWorkspaceLogs(keyUpDownMove, keyEnterSelect, keyExplorerTraverse, keyExplorerBack, keyExplorerFilter, keyExplorerActions, keyExplorerSettings, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit),
				},
				{
					title:    "Explorer detail",
					bindings: withWorkspaceLogs(keyUpDownScroll, keyExplorerActions, keyExplorerSettings, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit),
				},
				{
					title:    "Search footer",
					bindings: []key.Binding{keyEnterSend, keyExplorerSettings, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit},
				},
			}
		}
		return []helpSection{
			{
				title:    "Sidebar",
				bindings: withWorkspaceLogs(keyUpDownMove, keyEnterSelect, keyManage, keyKill, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit),
			},
			{
				title:    "Conversation",
				bindings: withWorkspaceLogs(keyUpDownScroll, keyManage, keyKill, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit),
			},
			{
				title:    "Composer",
				bindings: []key.Binding{keyEnterSend, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit},
			},
		}
	case *chatSetupScreen:
		if current.step == 2 {
			return []helpSection{
				{
					title:    "Selection",
					bindings: []key.Binding{keyUpDownMove, keySpaceToggle, keyEnterNext, keyEscBack, keyCtrlCQuit},
				},
			}
		}
		return []helpSection{
			{
				title:    "Selection",
				bindings: []key.Binding{keyUpDownMove, keyEnterSelect, keyEscBack, keyCtrlCQuit},
			},
		}
	case *markdownScreen:
		return []helpSection{
			{
				title:    "Document",
				bindings: []key.Binding{keyUpDownScroll, keyEscBack, keyCtrlCQuit},
			},
		}
	case *workScreen:
		return []helpSection{
			{
				title:    "Task",
				bindings: []key.Binding{keyEscBack, keyCtrlCQuit},
			},
		}
	default:
		return []helpSection{
			{
				title:    "Navigation",
				bindings: []key.Binding{keyUpDownMove, keyEnterSelect, keyEscBack, keyCtrlCQuit},
			},
		}
	}
}

// helpBindingsWithWorkspaceLogs prepends the workspace-log shortcut when it is actionable.
func helpBindingsWithWorkspaceLogs(current *chatScreen, bindings ...key.Binding) []key.Binding {
	result := append([]key.Binding{}, bindings...)
	if current == nil || !current.hasWorkspaceLogRow() {
		return result
	}
	for _, binding := range result {
		info := binding.Help()
		if strings.TrimSpace(info.Key) == strings.TrimSpace(keyWorkspaceLogs.Help().Key) {
			return result
		}
	}
	return append([]key.Binding{keyWorkspaceLogs}, result...)
}

// withHelpBinding ensures the global help key appears in every shortcut list.
func withHelpBinding(bindings ...key.Binding) []key.Binding {
	result := append([]key.Binding{}, bindings...)
	for _, binding := range result {
		info := binding.Help()
		keys := info.Key
		if strings.Contains(strings.TrimSpace(keys), "?") {
			return result
		}
	}
	return append(result, keyQuestionHelp)
}

// dedupeHelpBindings removes repeated help entries while preserving order.
func dedupeHelpBindings(bindings []key.Binding) []key.Binding {
	if len(bindings) == 0 {
		return nil
	}
	out := make([]key.Binding, 0, len(bindings))
	seen := map[string]struct{}{}
	for _, binding := range bindings {
		info := binding.Help()
		keys := strings.TrimSpace(info.Key)
		desc := strings.TrimSpace(info.Desc)
		if keys == "" && desc == "" {
			continue
		}
		id := keys + "|" + desc
		if _, ok := seen[id]; ok {
			continue
		}
		seen[id] = struct{}{}
		out = append(out, binding)
	}
	return out
}
