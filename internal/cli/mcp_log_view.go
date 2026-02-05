// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"strings"
	"time"

	"github.com/charmbracelet/bubbles/help"
	"github.com/charmbracelet/bubbles/key"
	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
)

// logViewResult describes the outcome of the log viewer.
type logViewResult int

const (
	// logViewBack returns to the previous menu.
	logViewBack logViewResult = iota
	// logViewStop stops the MCP server.
	logViewStop
	// logViewExit exits the interactive menu.
	logViewExit
)

// mcpLogView renders MCP server logs in a scrollable viewport.
type mcpLogView struct {
	instance *mcpInstance   // instance provides log output.
	viewport viewport.Model // viewport shows scrollable log content.
	help     help.Model     // help renders key bindings.
	keys     logViewKeyMap  // keys defines navigation bindings.
	ready    bool           // ready indicates viewport sizing.
	result   logViewResult  // result captures the selected outcome.
}

// newMCPLogView constructs a log viewer for an MCP instance.
func newMCPLogView(instance *mcpInstance) *mcpLogView {
	model := &mcpLogView{
		instance: instance,
		viewport: viewport.New(0, 0),
		help:     help.New(),
		keys:     newLogViewKeyMap(),
		result:   logViewBack,
	}
	model.help.ShowAll = false
	model.viewport.MouseWheelEnabled = true
	model.viewport.MouseWheelDelta = 3
	return model
}

// Run executes the log viewer program.
func (m *mcpLogView) Run() (logViewResult, error) {
	program := tea.NewProgram(m)
	finalModel, err := program.Run()
	if err != nil {
		return logViewExit, err
	}
	finalView, ok := finalModel.(*mcpLogView)
	if !ok {
		return logViewExit, fmt.Errorf("log viewer returned unexpected model")
	}
	return finalView.result, nil
}

// Init initializes the Bubble Tea model.
func (m *mcpLogView) Init() tea.Cmd {
	return logViewTick()
}

// Update handles Bubble Tea messages for the log viewer.
func (m *mcpLogView) Update(msg tea.Msg) (tea.Model, tea.Cmd) {
	if m == nil {
		return m, nil
	}
	switch msg := msg.(type) {
	case tea.KeyMsg:
		switch {
		case key.Matches(msg, m.keys.Back):
			m.result = logViewBack
			return m, tea.Quit
		case key.Matches(msg, m.keys.Stop):
			m.result = logViewStop
			return m, tea.Quit
		case key.Matches(msg, m.keys.Quit):
			m.result = logViewExit
			return m, tea.Quit
		}
	case tea.WindowSizeMsg:
		headerHeight := 2
		footerHeight := 1
		available := msg.Height - headerHeight - footerHeight
		if available < 1 {
			available = 1
		}
		m.viewport.Width = msg.Width
		m.viewport.Height = available
		m.ready = true
		if m.instance != nil && m.instance.Logs != nil {
			m.viewport.SetContent(m.instance.Logs.String())
			m.viewport.GotoBottom()
		}
	case logViewTickMsg:
		if m.instance != nil && m.instance.Logs != nil && m.instance.Logs.ConsumeChanged() {
			atBottom := m.viewport.AtBottom()
			m.viewport.SetContent(m.instance.Logs.String())
			if atBottom {
				m.viewport.GotoBottom()
			}
		}
		return m, logViewTick()
	}

	if m.ready {
		var cmd tea.Cmd
		m.viewport, cmd = m.viewport.Update(msg)
		return m, cmd
	}
	return m, nil
}

// View renders the log viewer UI.
func (m *mcpLogView) View() string {
	if m == nil {
		return ""
	}
	header := "MCP logs"
	if m.instance != nil {
		status := m.instance.status()
		title := fmt.Sprintf("%s (%s)", m.instance.ID, status)
		if m.instance.ListenAddr != "" {
			title = fmt.Sprintf("%s - %s%s", title, m.instance.ListenAddr, m.instance.Endpoint)
		}
		header = title
	}
	headerLine := header + "\n" + strings.Repeat("─", len(header))
	body := m.viewport.View()
	footer := m.help.View(m.keys)
	return fmt.Sprintf("%s\n%s\n%s", headerLine, body, footer)
}

// logViewTickMsg triggers periodic log refreshes.
type logViewTickMsg time.Time

// logViewTick schedules a log refresh tick.
func logViewTick() tea.Cmd {
	return tea.Tick(250*time.Millisecond, func(t time.Time) tea.Msg {
		return logViewTickMsg(t)
	})
}

// logViewKeyMap defines log view key bindings.
type logViewKeyMap struct {
	Up   key.Binding
	Down key.Binding
	Back key.Binding
	Stop key.Binding
	Quit key.Binding
}

// ShortHelp returns the short help bindings.
func (k logViewKeyMap) ShortHelp() []key.Binding {
	return []key.Binding{k.Up, k.Down, k.Back, k.Stop, k.Quit}
}

// FullHelp returns the full help bindings.
func (k logViewKeyMap) FullHelp() [][]key.Binding {
	return [][]key.Binding{{k.Up, k.Down, k.Back, k.Stop, k.Quit}}
}

// newLogViewKeyMap builds the key bindings for the log view.
func newLogViewKeyMap() logViewKeyMap {
	return logViewKeyMap{
		Up: key.NewBinding(
			key.WithKeys("up", "k"),
			key.WithHelp("↑/k", "scroll up"),
		),
		Down: key.NewBinding(
			key.WithKeys("down", "j"),
			key.WithHelp("↓/j", "scroll down"),
		),
		Back: key.NewBinding(
			key.WithKeys("b"),
			key.WithHelp("b", "back"),
		),
		Stop: key.NewBinding(
			key.WithKeys("s"),
			key.WithHelp("s", "stop"),
		),
		Quit: key.NewBinding(
			key.WithKeys("q", "ctrl+c"),
			key.WithHelp("q", "quit"),
		),
	}
}
