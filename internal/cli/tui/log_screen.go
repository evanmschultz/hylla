// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"
	"strings"
	"time"

	"github.com/charmbracelet/bubbles/list"
	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/lipgloss"
)

// logScreen renders log output in a scrollable viewport.
type logScreen struct {
	id       screenID
	title    string
	logs     LogBuffer
	viewport viewport.Model
	procList list.Model
	ready    bool
	done     <-chan error
	status   string
	stopFn   func() error
	service  Service
	activeID string
	// activeKind is either "mcp", "ingest", or empty.
	activeKind string
	width      int
	height     int
	sidebarW   int
}

// newLogScreen constructs a log screen.
func newLogScreen(title string, logs LogBuffer, done <-chan error, stopFn func() error) screen {
	return newLogScreenWithMeta(title, logs, done, stopFn, nil, "", "")
}

// newLogScreenWithMeta constructs a log screen with optional process metadata.
func newLogScreenWithMeta(
	title string,
	logs LogBuffer,
	done <-chan error,
	stopFn func() error,
	service Service,
	activeKind string,
	activeID string,
) screen {
	procList := list.New([]list.Item{}, list.NewDefaultDelegate(), 0, 0)
	procList.SetShowStatusBar(false)
	procList.SetShowHelp(false)
	procList.SetShowFilter(false)
	procList.SetShowPagination(false)
	procList.SetFilteringEnabled(false)
	procList.DisableQuitKeybindings()
	procList.Styles.Title = selectedOptionStyle().Padding(0, 1)
	procList.Styles.NoItems = bulletStyle()

	screen := &logScreen{
		id:         screenLogs,
		title:      title,
		logs:       logs,
		done:       done,
		status:     "running",
		stopFn:     stopFn,
		service:    service,
		activeKind: strings.TrimSpace(strings.ToLower(activeKind)),
		activeID:   strings.TrimSpace(activeID),
		procList:   procList,
	}
	screen.syncProcessList()
	return screen
}

func (l *logScreen) ID() screenID { return l.id }

func (l *logScreen) Init() tea.Cmd { return logTick() }

func (l *logScreen) SetSize(width, height int) {
	l.width = width
	l.height = height
	if l.viewport.Width == 0 {
		l.viewport = viewport.New(width, height)
	}
	frameWidth, frameHeight := logPaneFrameSize()
	headerHeight := 2
	available := height - headerHeight - frameHeight
	if available < 1 {
		available = 1
	}
	l.sidebarW = 0
	logWidth := width
	if l.showSidebar() {
		l.sidebarW = clampSidebarWidth(width)
		logWidth = width - l.sidebarW - 1
		minLogWidth := 20 + frameWidth
		if logWidth < minLogWidth {
			logWidth = minLogWidth
		}
		sidebarInnerWidth := l.sidebarW - frameWidth
		if sidebarInnerWidth < 12 {
			sidebarInnerWidth = 12
		}
		sidebarInnerHeight := height - frameHeight
		if sidebarInnerHeight < 1 {
			sidebarInnerHeight = 1
		}
		l.procList.SetSize(sidebarInnerWidth, sidebarInnerHeight)
	}
	l.viewport.Width = logWidth - frameWidth
	if l.viewport.Width < 20 {
		l.viewport.Width = 20
	}
	l.viewport.Height = available
	l.viewport.MouseWheelEnabled = true
	l.viewport.MouseWheelDelta = 3
	l.ready = true
	l.syncProcessList()
	if l.logs != nil {
		l.viewport.SetContent(l.logs.String())
		l.viewport.GotoBottom()
	}
}

func (l *logScreen) Help() string {
	if l.stopFn != nil {
		return renderHelpLine(l.width, keyUpDownScroll, keyStop, keyEscBack, keyCtrlCQuit)
	}
	return renderHelpLine(l.width, keyUpDownScroll, keyEscBack, keyCtrlCQuit)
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
		l.syncProcessList()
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
	lineWidth := len(strings.TrimSpace(header))
	if lineWidth < 20 {
		lineWidth = 20
	}
	main := fmt.Sprintf(
		"%s\n%s\n%s",
		titleStyle().Render(header),
		dividerStyle().Render(strings.Repeat("─", lineWidth)),
		l.viewport.View(),
	)
	mainPanel := paneFrameStyle(true).Render(main)
	if !l.showSidebar() {
		return mainPanel
	}
	return lipgloss.JoinHorizontal(
		lipgloss.Top,
		l.renderSidebar(),
		" ",
		mainPanel,
	)
}

type logTickMsg time.Time

// logProcessItem models a process row in the log sidebar.
type logProcessItem struct {
	title string
}

// Title returns the list item title.
func (i logProcessItem) Title() string { return i.title }

// Description returns the list item description.
func (i logProcessItem) Description() string { return "" }

// FilterValue returns the list filter value.
func (i logProcessItem) FilterValue() string { return i.title }

// showSidebar reports whether process sidebar should render for this viewport size.
func (l *logScreen) showSidebar() bool {
	return l != nil && l.service != nil && l.width >= 96
}

// renderSidebar renders current process status in a compact list panel.
func (l *logScreen) renderSidebar() string {
	content := strings.TrimRight(l.procList.View(), "\n")
	return paneFrameStyle(false).Render(content)
}

// syncProcessList updates sidebar rows from live service state.
func (l *logScreen) syncProcessList() {
	if l == nil || l.service == nil {
		return
	}
	var items []list.Item
	activeKey := strings.TrimSpace(strings.ToLower(l.activeKind)) + ":" + strings.TrimSpace(l.activeID)
	for _, instance := range l.service.MCPInstances() {
		key := "mcp:" + strings.TrimSpace(instance.ID)
		prefix := "•"
		if key == activeKey {
			prefix = ">"
		}
		label := fmt.Sprintf("%s MCP %s", prefix, strings.TrimSpace(instance.ID))
		if status := strings.TrimSpace(instance.Status); status != "" {
			label = fmt.Sprintf("%s (%s)", label, status)
		}
		items = append(items, logProcessItem{title: label})
	}
	for _, instance := range l.service.InspectInstances() {
		key := "ingest:" + strings.TrimSpace(instance.ID)
		prefix := "•"
		if key == activeKey {
			prefix = ">"
		}
		label := fmt.Sprintf("%s Ingest %s", prefix, strings.TrimSpace(instance.ID))
		if status := strings.TrimSpace(instance.Status); status != "" {
			label = fmt.Sprintf("%s (%s)", label, status)
		}
		items = append(items, logProcessItem{title: label})
	}
	if len(items) == 0 {
		items = append(items, logProcessItem{title: "No running jobs"})
	}
	l.procList.Title = "Processes"
	l.procList.SetItems(items)
}

func logTick() tea.Cmd {
	return tea.Tick(250*time.Millisecond, func(t time.Time) tea.Msg {
		return logTickMsg(t)
	})
}

// logPaneFrameSize returns horizontal and vertical frame costs for log panes.
func logPaneFrameSize() (int, int) {
	style := paneFrameStyle(false)
	return style.GetHorizontalFrameSize(), style.GetVerticalFrameSize()
}
