// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"github.com/charmbracelet/bubbles/key"
	tea "github.com/charmbracelet/bubbletea"
)

// Shared key bindings for consistent help output across screens.
var (
	keyUpDownMove       = key.NewBinding(key.WithKeys("up", "down", "k", "j"), key.WithHelp("↑/↓", "move"))
	keyUpDownScroll     = key.NewBinding(key.WithKeys("up", "down", "k", "j"), key.WithHelp("↑/↓", "scroll"))
	keyEnterSelect      = key.NewBinding(key.WithKeys("enter"), key.WithHelp("enter", "select"))
	keyEnterNext        = key.NewBinding(key.WithKeys("enter"), key.WithHelp("enter", "next"))
	keyEnterSend        = key.NewBinding(key.WithKeys("enter"), key.WithHelp("enter", "send"))
	keySpaceToggle      = key.NewBinding(key.WithKeys("space"), key.WithHelp("space", "toggle"))
	keyCtrlASelectAll   = key.NewBinding(key.WithKeys("ctrl+a"), key.WithHelp("ctrl+a", "toggle all"))
	keyUpdatePolicy     = key.NewBinding(key.WithKeys("p"), key.WithHelp("p", "policy"))
	keyUpdateSource     = key.NewBinding(key.WithKeys("s"), key.WithHelp("s", "source"))
	keyTabNext          = key.NewBinding(key.WithKeys("tab"), key.WithHelp("tab", "next pane"))
	keyShiftTabPrev     = key.NewBinding(key.WithKeys("shift+tab"), key.WithHelp("shift+tab", "prev pane"))
	keyEscBack          = key.NewBinding(key.WithKeys("esc"), key.WithHelp("esc", "back"))
	keyCtrlCQuit        = key.NewBinding(key.WithKeys("ctrl+c"), key.WithHelp("ctrl+c", "quit"))
	keyQuestionHelp     = key.NewBinding(key.WithKeys("?"), key.WithHelp("?", "help"))
	keyCtrlKHome        = key.NewBinding(key.WithKeys("ctrl+k"), key.WithHelp("ctrl+k", "home"))
	keyManage           = key.NewBinding(key.WithKeys("m"), key.WithHelp("m", "manage"))
	keyKill             = key.NewBinding(key.WithKeys("x"), key.WithHelp("x", "close/stop/dismiss"))
	keyWorkspaceLogs    = key.NewBinding(key.WithKeys("L"), key.WithHelp("L", "workspace logs"))
	keyExplorerActions  = key.NewBinding(key.WithKeys("a"), key.WithHelp("a", "actions"))
	keyExplorerSettings = key.NewBinding(key.WithKeys("ctrl+o"), key.WithHelp("ctrl+o", "settings"))
	keyExplorerBack     = key.NewBinding(key.WithKeys("["), key.WithHelp("[", "back results"))
	keyExplorerTraverse = key.NewBinding(key.WithKeys("]"), key.WithHelp("]", "traverse"))
	keyExplorerFilter   = key.NewBinding(key.WithKeys("/"), key.WithHelp("/", "filter rows"))
	keyLogsFilter       = key.NewBinding(key.WithKeys("/"), key.WithHelp("/", "filter logs"))
	keyLogsOptions      = key.NewBinding(
		key.WithKeys("ctrl+o"),
		key.WithHelp("ctrl+o", "log settings"),
	)
	keyLogsCopy = key.NewBinding(
		key.WithKeys("ctrl+y"),
		key.WithHelp("ctrl+y", "copy logs"),
	)
)

// matchesBackKey reports whether a key should trigger a back action.
func matchesBackKey(msg tea.KeyMsg) bool {
	return msg.String() == "esc"
}

// matchesQuitKey reports whether a key should trigger quit handling.
func matchesQuitKey(msg tea.KeyMsg) bool {
	return msg.String() == "ctrl+c"
}

// matchesHelpKey reports whether a key should open the shortcuts help modal.
func matchesHelpKey(msg tea.KeyMsg) bool {
	return msg.String() == "?"
}

// matchesHomeKey reports whether a key should open the home/command modal.
func matchesHomeKey(msg tea.KeyMsg) bool {
	return msg.String() == "ctrl+k"
}

// matchesWorkspaceLogsKey reports whether a key should jump directly to workspace logs.
func matchesWorkspaceLogsKey(msg tea.KeyMsg) bool {
	if key.Matches(msg, keyWorkspaceLogs) {
		return true
	}
	return len(msg.Runes) == 1 && msg.Runes[0] == 'L'
}
