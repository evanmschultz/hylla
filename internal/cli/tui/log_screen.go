// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"
	"strings"
	"time"

	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
)

// logScreen renders log output in a scrollable viewport.
type logScreen struct {
	id       screenID
	title    string
	logs     LogBuffer
	viewport viewport.Model
	ready    bool
	done     <-chan error
	status   string
	stopFn   func() error
}

// newLogScreen constructs a log screen.
func newLogScreen(title string, logs LogBuffer, done <-chan error, stopFn func() error) screen {
	return &logScreen{
		id:     screenLogs,
		title:  title,
		logs:   logs,
		done:   done,
		status: "running",
		stopFn: stopFn,
	}
}

func (l *logScreen) ID() screenID { return l.id }

func (l *logScreen) Init() tea.Cmd { return logTick() }

func (l *logScreen) SetSize(width, height int) {
	if l.viewport.Width == 0 {
		l.viewport = viewport.New(width, height)
	}
	headerHeight := 2
	footerHeight := 1
	available := height - headerHeight - footerHeight
	if available < 1 {
		available = 1
	}
	l.viewport.Width = width
	l.viewport.Height = available
	l.viewport.MouseWheelEnabled = true
	l.viewport.MouseWheelDelta = 3
	l.ready = true
	if l.logs != nil {
		l.viewport.SetContent(l.logs.String())
		l.viewport.GotoBottom()
	}
}

func (l *logScreen) Help() string {
	if l.stopFn != nil {
		return "↑/↓ scroll • s stop • b back • q quit"
	}
	return "↑/↓ scroll • b back • q quit"
}

func (l *logScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	switch msg := msg.(type) {
	case tea.KeyMsg:
		if msg.String() == "s" && l.stopFn != nil {
			if err := l.stopFn(); err != nil {
				return l, openModalCmd(newErrorModal(
					"Stop failed",
					[]string{err.Error()},
					"log-stop",
				))
			}
			l.status = "stopped"
			return l, nil
		}
	case logTickMsg:
		if l.logs != nil && l.logs.ConsumeChanged() {
			atBottom := l.viewport.AtBottom()
			l.viewport.SetContent(l.logs.String())
			if atBottom {
				l.viewport.GotoBottom()
			}
		}
		if l.done != nil {
			select {
			case err := <-l.done:
				if err != nil {
					l.status = "error"
					return l, openModalCmd(newErrorModal(
						"Job failed",
						[]string{err.Error()},
						"log-error",
					))
				}
				l.status = "completed"
			default:
			}
		}
		return l, logTick()
	}
	if l.ready {
		var cmd tea.Cmd
		l.viewport, cmd = l.viewport.Update(msg)
		return l, cmd
	}
	return l, nil
}

func (l *logScreen) View() string {
	header := l.title
	if strings.TrimSpace(l.status) != "" {
		header = fmt.Sprintf("%s (%s)", l.title, l.status)
	}
	headerLine := header + "\n" + strings.Repeat("─", len(header))
	return fmt.Sprintf("%s\n%s", headerLine, l.viewport.View())
}

type logTickMsg time.Time

func logTick() tea.Cmd {
	return tea.Tick(250*time.Millisecond, func(t time.Time) tea.Msg {
		return logTickMsg(t)
	})
}
