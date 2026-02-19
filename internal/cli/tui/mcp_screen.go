// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"
	"time"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"
)

const (
	// mcpGraphOptionsTimeout bounds graph option discovery so the form never hangs.
	mcpGraphOptionsTimeout = 4 * time.Second
	// mcpStartTimeout bounds MCP startup preflight so launching can't block forever.
	mcpStartTimeout = 20 * time.Second
)

// mcpScreenAction captures MCP screen intent.
type mcpScreenAction string

const (
	// mcpActionStart starts a new MCP server.
	mcpActionStart mcpScreenAction = "start"
	// mcpActionManage opens running-instance management.
	mcpActionManage mcpScreenAction = "manage"
)

type mcpScreen struct {
	service    Service
	form       *huh.Form
	action     mcpScreenAction
	listenAddr string
	endpoint   string
	graphRefs  []string
	graphCount int
}

func newMCPScreen(service Service) screen {
	screen := &mcpScreen{
		service:    service,
		action:     mcpActionStart,
		listenAddr: defaultMCPListenAddr(),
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
	return renderHelpLine(0, keyUpDownMove, keyEnterSelect, keyEscBack, keyCtrlCQuit)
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
		if m.action == mcpActionManage {
			if len(m.service.MCPInstances()) == 0 {
				resetCmd := m.resetForm()
				return m, tea.Batch(
					resetCmd,
					openModalCmd(newErrorModal(
						"No MCP server",
						[]string{"No running MCP servers found. Start one first."},
						"mcp-manage-none",
					)),
				)
			}
			resetCmd := m.resetForm()
			return m, tea.Batch(resetCmd, pushScreenCmd(newStatusScreen(m.service)))
		}
		if m.graphCount == 0 {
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
		if len(m.graphRefs) == 0 {
			resetCmd := m.resetForm()
			return m, tea.Batch(
				resetCmd,
				openModalCmd(newErrorModal(
					"Select at least one graph",
					[]string{"Choose one or more running Dgraph graphs to serve via MCP."},
					"mcp-graph-required",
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
			return pushScreenCmd(newLogScreenWithMeta("MCP logs", instance.Logs, nil, stopFn, m.service, "mcp", instance.ID)), nil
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
	return screenFrameStyle().Render(strings.TrimRight(m.form.View(), "\n"))
}

func (m *mcpScreen) buildForm() {
	ctx, cancel := context.WithTimeout(context.Background(), mcpGraphOptionsTimeout)
	defer cancel()
	graphs, _ := m.service.MCPGraphOptions(ctx)
	graphs = dedupeGraphOptions(graphs)
	m.graphCount = len(graphs)
	runningInstances := m.service.MCPInstances()
	if len(runningInstances) == 0 && m.action == mcpActionManage {
		m.action = mcpActionStart
	}
	options := []huh.Option[string]{}
	available := map[string]struct{}{}
	for _, graph := range graphs {
		label := graph.Label
		if strings.TrimSpace(label) == "" {
			label = graph.Name
		}
		value := strings.TrimSpace(graph.Name)
		if value == "" {
			continue
		}
		available[value] = struct{}{}
		options = append(options, huh.NewOption(label, value))
	}
	filtered := make([]string, 0, len(m.graphRefs))
	for _, graphRef := range m.graphRefs {
		graphRef = strings.TrimSpace(graphRef)
		if graphRef == "" {
			continue
		}
		if _, ok := available[graphRef]; !ok {
			continue
		}
		filtered = append(filtered, graphRef)
	}
	m.graphRefs = filtered
	if len(m.graphRefs) == 0 && len(options) > 0 {
		defaultGraph := strings.TrimSpace(m.service.Config().MCP.DefaultGraph)
		selectedGraphRef := selectDefaultMCPGraphRef(options, defaultGraph)
		if selectedGraphRef != "" {
			m.graphRefs = []string{selectedGraphRef}
		}
		for idx := range options {
			if options[idx].Value == selectedGraphRef {
				options[idx] = options[idx].Selected(true)
				continue
			}
			options[idx] = options[idx].Selected(false)
		}
	} else {
		selected := map[string]struct{}{}
		for _, graphRef := range m.graphRefs {
			selected[graphRef] = struct{}{}
		}
		for idx := range options {
			if _, ok := selected[options[idx].Value]; ok {
				options[idx] = options[idx].Selected(true)
			}
		}
	}
	graphDescription := "Select one or more Dgraph graphs. Return to the main menu to start Dgraph if needed."
	if m.graphCount == 0 {
		graphDescription = "No running Dgraph graphs detected. Start Dgraph from the main menu, then try again."
	}
	mcpActionOptions := []huh.Option[mcpScreenAction]{
		huh.NewOption("Start new MCP server", mcpActionStart),
	}
	if len(runningInstances) > 0 {
		mcpActionOptions = append(mcpActionOptions, huh.NewOption("Manage running MCP servers", mcpActionManage))
	}
	actionDescription := "Start a new MCP server for selected graphs."
	if len(runningInstances) > 0 {
		actionDescription = buildMCPInstanceSummary(runningInstances)
	}
	m.form = huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[mcpScreenAction]().
				Title("MCP action").
				Description("Choose whether to start or manage MCP servers.").
				Options(mcpActionOptions...).
				Value(&m.action),
		).
			Title("Action").
			Description(actionDescription),
		huh.NewGroup(
			huh.NewInput().Title("Listen address").Value(&m.listenAddr),
			huh.NewInput().Title("Endpoint path").Value(&m.endpoint),
		).
			Title("MCP server").
			Description("Defaults: listen :8090, endpoint /mcp.").
			WithHideFunc(func() bool { return m.action != mcpActionStart }),
		huh.NewGroup(
			huh.NewMultiSelect[string]().
				Title("Graphs to serve").
				Description("Use space to toggle selections.").
				Options(options...).
				Validate(func(values []string) error {
					if m.graphCount == 0 {
						return nil
					}
					if len(values) == 0 {
						return fmt.Errorf("choose at least one graph")
					}
					return nil
				}).
				Value(&m.graphRefs),
		).
			Title("Graph selection").
			Description(graphDescription).
			WithHideFunc(func() bool { return m.action != mcpActionStart }),
	).WithShowHelp(false).WithShowErrors(true)
}

func (m *mcpScreen) startMCP() (*MCPInstance, error) {
	ctx, cancel := context.WithTimeout(context.Background(), mcpStartTimeout)
	defer cancel()
	options := MCPOptions{
		ListenAddr: m.listenAddr,
		Endpoint:   m.endpoint,
		GraphRefs:  append([]string{}, m.graphRefs...),
	}
	instance, err := m.service.StartMCP(ctx, options)
	if err != nil {
		if errors.Is(err, context.DeadlineExceeded) {
			return nil, fmt.Errorf("mcp startup timed out after %s", mcpStartTimeout)
		}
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

// buildMCPInstanceSummary renders running MCP instances for the action description.
func buildMCPInstanceSummary(instances []MCPInstance) string {
	if len(instances) == 0 {
		return "No running MCP servers."
	}
	lines := []string{"Running MCP servers:"}
	for _, instance := range instances {
		label := strings.TrimSpace(instance.ID)
		if label == "" {
			continue
		}
		status := strings.TrimSpace(instance.Status)
		if status != "" {
			label = fmt.Sprintf("%s (%s)", label, status)
		}
		listen := strings.TrimSpace(instance.ListenAddr)
		endpoint := "/" + strings.TrimLeft(strings.TrimSpace(instance.Endpoint), "/")
		if endpoint == "/" {
			endpoint = "/mcp"
		}
		if listen != "" {
			label = fmt.Sprintf("%s - %s%s", label, listen, endpoint)
		}
		lines = append(lines, "- "+label)
	}
	return strings.Join(lines, "\n")
}

// defaultMCPListenAddr returns the deterministic default listen address for new MCP servers.
func defaultMCPListenAddr() string {
	if override := strings.TrimSpace(os.Getenv("HYLLA_TUI_DEFAULT_MCP_LISTEN_ADDR")); override != "" {
		return override
	}
	// Keep the default deterministic so external MCP clients can depend on a
	// stable local endpoint without hidden TUI-side port drift.
	return ":8090"
}

// selectDefaultMCPGraphRef chooses one default graph option by config preference then list order.
func selectDefaultMCPGraphRef(options []huh.Option[string], preferred string) string {
	preferred = strings.TrimSpace(preferred)
	if preferred != "" {
		for _, option := range options {
			if strings.TrimSpace(option.Value) == preferred {
				return preferred
			}
		}
	}
	for _, option := range options {
		value := strings.TrimSpace(option.Value)
		if value != "" {
			return value
		}
	}
	return ""
}
