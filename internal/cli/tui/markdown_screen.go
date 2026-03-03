// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"
	"strings"

	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/glamour"
	"github.com/charmbracelet/glamour/styles"
)

// markdownScreen renders markdown content in a viewport.
type markdownScreen struct {
	id                screenID
	title             string
	content           string
	renderer          *glamour.TermRenderer
	rendererWrapWidth int
	viewport          viewport.Model
	ready             bool
	width             int
}

func newMarkdownScreen(id screenID, title string, content string) screen {
	return &markdownScreen{
		id:      id,
		title:   title,
		content: content,
	}
}

func (m *markdownScreen) ID() screenID { return m.id }

func (m *markdownScreen) Init() tea.Cmd { return nil }

func (m *markdownScreen) SetSize(width, height int) {
	contentWidth := screenFrameContentWidth(width)
	m.width = width
	if m.viewport.Width == 0 {
		m.viewport = viewport.New(contentWidth, height)
	}
	headerHeight := 2
	footerHeight := 1
	available := height - headerHeight - footerHeight
	if available < 1 {
		available = 1
	}
	m.viewport.Width = contentWidth
	m.viewport.Height = available
	m.viewport.MouseWheelEnabled = true
	m.viewport.MouseWheelDelta = 3
	m.ready = true
	wrapWidth := contentWidth - 4
	if wrapWidth < 1 {
		wrapWidth = 1
	}
	if m.renderer == nil || m.rendererWrapWidth != wrapWidth {
		renderer, err := glamour.NewTermRenderer(
			glamour.WithStandardStyle(styles.DarkStyle),
			glamour.WithWordWrap(wrapWidth),
		)
		if err == nil {
			m.renderer = renderer
			m.rendererWrapWidth = wrapWidth
		}
	}
	m.render()
}

func (m *markdownScreen) Help() string {
	return renderHelpLine(m.width, keyUpDownScroll, keyEscBack, keyCtrlCQuit)
}

func (m *markdownScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	if m.ready {
		var cmd tea.Cmd
		m.viewport, cmd = m.viewport.Update(msg)
		return m, cmd
	}
	return m, nil
}

func (m *markdownScreen) View() string {
	dividerWidth := len(strings.TrimSpace(m.title))
	if dividerWidth < 16 {
		dividerWidth = 16
	}
	content := fmt.Sprintf(
		"%s\n%s\n%s",
		titleStyle().Render(m.title),
		dividerStyle().Render(strings.Repeat("─", dividerWidth)),
		m.viewport.View(),
	)
	return screenFrameStyle().Render(content)
}

func (m *markdownScreen) render() {
	if m.renderer == nil {
		m.viewport.SetContent(m.content)
		return
	}
	rendered, err := m.renderer.Render(m.content)
	if err != nil {
		m.viewport.SetContent(m.content)
		return
	}
	m.viewport.SetContent(rendered)
}
