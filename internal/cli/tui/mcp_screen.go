// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"strings"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"
)

type mcpScreen struct {
	service    Service
	form       *huh.Form
	listenAddr string
	endpoint   string
	graphRefs  []string
	graphCount int
}

func newMCPScreen(service Service) screen {
	screen := &mcpScreen{
		service:    service,
		listenAddr: ":8090",
		endpoint:   "/mcp",
	}
	screen.buildForm()
	return screen
}

func (m *mcpScreen) ID() screenID { return screenMCP }

func (m *mcpScreen) Init() tea.Cmd {
	if m.form == nil {
		return nil
	}
	return m.form.Init()
}

func (m *mcpScreen) SetSize(width, height int) {
	_ = width
	_ = height
}

func (m *mcpScreen) Help() string {
	return "↑/↓ move • enter select • b back • q quit"
}

func (m *mcpScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	if m.form == nil {
		return m, nil
	}
	form, cmd := m.form.Update(msg)
	if updated, ok := form.(*huh.Form); ok {
		m.form = updated
	}
	if m.form.State == huh.StateCompleted {
		if m.graphCount == 0 && len(m.graphRefs) == 0 {
			resetCmd := m.resetForm()
			return m, tea.Batch(
				resetCmd,
				openModalCmd(newErrorModal(
					"No Dgraph graphs",
					[]string{"Start Dgraph from the main menu, then try again."},
					"mcp-graphs",
				)),
			)
		}
		work := func() (tea.Cmd, error) {
			instance, err := m.startMCP()
			if err != nil {
				return nil, err
			}
			stopFn := func() error {
				return m.service.StopMCP(context.Background(), instance.ID)
			}
			return pushScreenCmd(newLogScreen("MCP logs", instance.Logs, nil, stopFn)), nil
		}
		resetCmd := m.resetForm()
		return m, tea.Batch(
			resetCmd,
			pushScreenCmd(newWorkScreen("Starting MCP", "Launching server...", work)),
		)
	}
	return m, cmd
}

func (m *mcpScreen) View() string {
	if m.form == nil {
		return ""
	}
	return strings.TrimRight(m.form.View(), "\n")
}

func (m *mcpScreen) buildForm() {
	graphs, _ := m.service.MCPGraphOptions(context.Background())
	graphs = dedupeGraphOptions(graphs)
	m.graphCount = len(graphs)
	options := []huh.Option[string]{}
	for _, graph := range graphs {
		label := graph.Label
		if strings.TrimSpace(label) == "" {
			label = graph.Name
		}
		options = append(options, huh.NewOption(label, graph.Name))
	}
	graphDescription := "Select one or more Dgraph graphs. Return to the main menu to start Dgraph if needed."
	if m.graphCount == 0 {
		graphDescription = "No running Dgraph graphs detected. Start Dgraph from the main menu, then try again."
	}
	m.form = huh.NewForm(
		huh.NewGroup(
			huh.NewInput().Title("Listen address").Value(&m.listenAddr),
			huh.NewInput().Title("Endpoint path").Value(&m.endpoint),
		).
			Title("MCP server").
			Description("Defaults: listen :8090, endpoint /mcp."),
		huh.NewGroup(
			huh.NewMultiSelect[string]().
				Title("Graphs to serve (empty = defaults)").
				Options(options...).
				Value(&m.graphRefs),
		).
			Title("Graph selection").
			Description(graphDescription),
	).WithShowHelp(false).WithShowErrors(false)
}

func (m *mcpScreen) startMCP() (*MCPInstance, error) {
	options := MCPOptions{
		ListenAddr: m.listenAddr,
		Endpoint:   m.endpoint,
		GraphRefs:  append([]string{}, m.graphRefs...),
	}
	instance, err := m.service.StartMCP(context.Background(), options)
	if err != nil {
		return nil, err
	}
	if instance == nil {
		return nil, fmt.Errorf("mcp did not start")
	}
	return instance, nil
}

// resetForm rebuilds the MCP form to clear completion state.
func (m *mcpScreen) resetForm() tea.Cmd {
	m.buildForm()
	if m.form == nil {
		return nil
	}
	return m.form.Init()
}
