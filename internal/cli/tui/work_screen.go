// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"

	"github.com/charmbracelet/bubbles/spinner"
	tea "github.com/charmbracelet/bubbletea"
)

// workScreen renders a spinner while a task runs.
type workScreen struct {
	title   string
	message string
	spinner spinner.Model
	work    func() (tea.Cmd, error)
}

// workDoneMsg reports task completion.
type workDoneMsg struct {
	err  error
	next tea.Cmd
}

// newWorkScreen constructs a work screen.
func newWorkScreen(title string, message string, work func() (tea.Cmd, error)) screen {
	sp := spinner.New()
	sp.Spinner = spinner.Line
	return &workScreen{
		title:   title,
		message: message,
		spinner: sp,
		work:    work,
	}
}

func (w *workScreen) ID() screenID { return screenWork }

func (w *workScreen) Init() tea.Cmd {
	if w.work == nil {
		return nil
	}
	return tea.Batch(w.spinner.Tick, func() tea.Msg {
		next, err := w.work()
		return workDoneMsg{err: err, next: next}
	})
}

func (w *workScreen) SetSize(width, height int) {
	_ = width
	_ = height
}

func (w *workScreen) Help() string {
	return "working… • b back • q quit"
}

func (w *workScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	switch msg := msg.(type) {
	case spinner.TickMsg:
		var cmd tea.Cmd
		w.spinner, cmd = w.spinner.Update(msg)
		return w, cmd
	case workDoneMsg:
		if msg.err != nil {
			return w, openModalCmd(newErrorModal(
				"Operation failed",
				[]string{msg.err.Error()},
				"work-error",
			))
		}
		if msg.next != nil {
			return w, msg.next
		}
		return w, openModalCmd(newErrorModal(
			"Done",
			[]string{"Operation completed successfully."},
			"work-done",
		))
	}
	return w, nil
}

func (w *workScreen) View() string {
	line := fmt.Sprintf("%s %s", w.spinner.View(), w.message)
	if w.title == "" {
		return line
	}
	return w.title + "\n\n" + line
}
