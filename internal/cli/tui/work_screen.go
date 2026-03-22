// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"
	"strings"

	"github.com/charmbracelet/bubbles/spinner"
	tea "github.com/charmbracelet/bubbletea"
)

// workScreen renders a spinner while a task runs.
type workScreen struct {
	title    string
	message  string
	spinner  spinner.Model
	work     func() (tea.Cmd, error)
	done     chan workDoneMsg
	finished bool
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
	if w.done == nil {
		w.done = make(chan workDoneMsg, 1)
		go func() {
			next, err := w.work()
			w.done <- workDoneMsg{err: err, next: next}
		}()
	}
	return w.spinner.Tick
}

func (w *workScreen) SetSize(width, height int) {
	_ = width
	_ = height
}

func (w *workScreen) Help() string {
	return renderHelpLine(0, keyCtrlCQuit)
}

func (w *workScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	switch msg := msg.(type) {
	case spinner.TickMsg:
		var cmd tea.Cmd
		w.spinner, cmd = w.spinner.Update(msg)
		if result, ok := w.pollDone(); ok {
			return w.handleWorkDone(result)
		}
		return w, cmd
	case workDoneMsg:
		return w.handleWorkDone(msg)
	}
	if result, ok := w.pollDone(); ok {
		return w.handleWorkDone(result)
	}
	return w, nil
}

func (w *workScreen) View() string {
	indicator := strings.TrimSpace(w.spinner.View())
	if indicator == "" {
		indicator = "..."
	}
	line := introStyle().Render(fmt.Sprintf("%s %s", indicator, w.message))
	if w.title == "" {
		return screenFrameStyle().Render(line)
	}
	return screenFrameStyle().Render(titleStyle().Render(w.title) + "\n\n" + line)
}

// HandleBack consumes Esc so in-flight work cannot be popped out from under its completion path.
func (w *workScreen) HandleBack() (tea.Cmd, bool) {
	if w == nil {
		return nil, false
	}
	if !w.finished {
		return openModalCmd(newErrorModal(
			"Task running",
			[]string{"Wait for the current task to finish."},
			"work-running",
		)), true
	}
	return nil, true
}

// pollDone consumes the async work result once available.
func (w *workScreen) pollDone() (workDoneMsg, bool) {
	if w == nil || w.done == nil || w.finished {
		return workDoneMsg{}, false
	}
	select {
	case result := <-w.done:
		w.finished = true
		return result, true
	default:
		return workDoneMsg{}, false
	}
}

// handleWorkDone returns commands for completed async work.
func (w *workScreen) handleWorkDone(msg workDoneMsg) (screen, tea.Cmd) {
	if msg.err != nil {
		return w, tea.Batch(
			popScreenCmd(),
			openModalCmd(newErrorModal(
				"Operation failed",
				[]string{msg.err.Error()},
				"work-error",
			)),
		)
	}
	if msg.next != nil {
		return w, msg.next
	}
	return w, tea.Batch(
		popScreenCmd(),
		openModalCmd(newErrorModal(
			"Done",
			[]string{"Operation completed successfully."},
			"work-done",
		)),
	)
}
