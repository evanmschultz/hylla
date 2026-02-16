// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"strings"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"
)

type statusAction string

const (
	statusBack       statusAction = "back"
	statusViewLog    statusAction = "view-logs"
	statusStopMCP    statusAction = "stop-mcp"
	statusViewIngest statusAction = "view-ingest"
)

type statusScreen struct {
	service          Service
	form             *huh.Form
	action           statusAction
	selectedID       string
	selectedIngestID string
}

func newStatusScreen(service Service) screen {
	screen := &statusScreen{service: service, action: statusBack}
	screen.buildForm()
	return screen
}

func (s *statusScreen) ID() screenID { return screenStatus }

func (s *statusScreen) Init() tea.Cmd {
	if s.form == nil {
		return nil
	}
	return s.form.Init()
}

func (s *statusScreen) SetSize(width, height int) {
	_ = width
	_ = height
}

func (s *statusScreen) Help() string {
	return renderHelpLine(0, keyUpDownMove, keyEnterSelect, keyEscBack, keyCtrlCQuit)
}

func (s *statusScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	if s.form == nil {
		return s, nil
	}
	form, cmd := s.form.Update(msg)
	if updated, ok := form.(*huh.Form); ok {
		s.form = updated
	}
	if s.form.State == huh.StateCompleted {
		switch s.action {
		case statusBack:
			resetCmd := s.resetForm()
			return s, tea.Batch(resetCmd, popScreenCmd())
		case statusViewLog:
			instance, ok := s.findMCPInstance()
			if !ok {
				resetCmd := s.resetForm()
				return s, tea.Batch(
					resetCmd,
					openModalCmd(newErrorModal(
						"No MCP server",
						[]string{"Select a running MCP server first."},
						"status-mcp",
					)),
				)
			}
			stopFn := func() error {
				return s.service.StopMCP(context.Background(), instance.ID)
			}
			resetCmd := s.resetForm()
			return s, tea.Batch(
				resetCmd,
				pushScreenCmd(newLogScreenWithMeta("MCP logs", instance.Logs, nil, stopFn, s.service, "mcp", instance.ID)),
			)
		case statusStopMCP:
			instance, ok := s.findMCPInstance()
			if !ok {
				resetCmd := s.resetForm()
				return s, tea.Batch(
					resetCmd,
					openModalCmd(newErrorModal(
						"No MCP server",
						[]string{"Select a running MCP server first."},
						"status-mcp",
					)),
				)
			}
			if err := s.service.StopMCP(context.Background(), instance.ID); err != nil {
				resetCmd := s.resetForm()
				return s, tea.Batch(
					resetCmd,
					openModalCmd(newErrorModal(
						"Stop failed",
						[]string{err.Error()},
						"status-stop",
					)),
				)
			}
			resetCmd := s.resetForm()
			return s, tea.Batch(
				resetCmd,
				openModalCmd(newErrorModal(
					"MCP stopped",
					[]string{fmt.Sprintf("%s stopped.", instance.ID)},
					"status-stopped",
				)),
			)
		case statusViewIngest:
			instance, ok := s.findInspectInstance()
			if !ok {
				resetCmd := s.resetForm()
				return s, tea.Batch(
					resetCmd,
					openModalCmd(newErrorModal(
						"No ingest run",
						[]string{"Select a running ingest run first."},
						"status-ingest",
					)),
				)
			}
			resetCmd := s.resetForm()
			return s, tea.Batch(
				resetCmd,
				pushScreenCmd(newLogScreenWithMeta("Ingest logs", instance.Logs, instance.Done, nil, s.service, "ingest", instance.ID)),
			)
		}
	}
	return s, cmd
}

func (s *statusScreen) View() string {
	if s.form == nil {
		return ""
	}
	return screenFrameStyle().Render(strings.TrimRight(s.form.View(), "\n"))
}

func (s *statusScreen) buildForm() {
	description := s.buildDescription()
	options := []huh.Option[statusAction]{
		huh.NewOption("Back to main menu", statusBack),
		huh.NewOption("View MCP logs", statusViewLog),
		huh.NewOption("Stop MCP server", statusStopMCP),
		huh.NewOption("View ingest logs", statusViewIngest),
	}
	mcpOptions := []huh.Option[string]{}
	for _, instance := range s.service.MCPInstances() {
		label := fmt.Sprintf("%s (%s)", instance.ID, instance.Status)
		if strings.TrimSpace(instance.ListenAddr) != "" {
			label = fmt.Sprintf("%s - %s%s", label, instance.ListenAddr, instance.Endpoint)
		}
		mcpOptions = append(mcpOptions, huh.NewOption(label, instance.ID))
	}
	ingestOptions := []huh.Option[string]{}
	for _, instance := range s.service.InspectInstances() {
		label := fmt.Sprintf("%s (%s)", instance.ID, instance.Status)
		ingestOptions = append(ingestOptions, huh.NewOption(label, instance.ID))
	}
	s.form = huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[statusAction]().
				Title("Running instances").
				Description(description).
				Options(options...).
				Value(&s.action),
		),
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Select MCP server").
				Options(mcpOptions...).
				Value(&s.selectedID),
		).WithHideFunc(func() bool {
			return s.action == statusBack || len(mcpOptions) == 0
		}),
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Select ingest run").
				Options(ingestOptions...).
				Value(&s.selectedIngestID),
		).WithHideFunc(func() bool {
			return s.action != statusViewIngest || len(ingestOptions) == 0
		}),
	).WithShowHelp(false).WithShowErrors(false)
}

func (s *statusScreen) buildDescription() string {
	lines := []string{"Dgraph containers:"}
	containers, err := s.service.ListDgraphContainers(context.Background())
	if err != nil {
		lines = append(lines, fmt.Sprintf("- Docker status unavailable (%v).", err))
	} else if len(containers) == 0 {
		lines = append(lines, "- No Dgraph containers found.")
	} else {
		for _, container := range containers {
			label := container.Name
			if strings.TrimSpace(container.Status) != "" {
				label = fmt.Sprintf("%s (%s)", label, container.Status)
			}
			if strings.TrimSpace(container.Ports) != "" {
				label = fmt.Sprintf("%s - %s", label, container.Ports)
			}
			lines = append(lines, "- "+label)
		}
	}
	lines = append(lines, "", "MCP servers:")
	if len(s.service.MCPInstances()) == 0 {
		lines = append(lines, "- No MCP servers running.")
	} else {
		for _, instance := range s.service.MCPInstances() {
			label := fmt.Sprintf("%s (%s)", instance.ID, instance.Status)
			if strings.TrimSpace(instance.ListenAddr) != "" {
				label = fmt.Sprintf("%s - %s%s", label, instance.ListenAddr, instance.Endpoint)
			}
			lines = append(lines, "- "+label)
		}
	}
	lines = append(lines, "", "Ingest runs:")
	if len(s.service.InspectInstances()) == 0 {
		lines = append(lines, "- No ingest runs running.")
	} else {
		for _, instance := range s.service.InspectInstances() {
			label := fmt.Sprintf("%s (%s)", instance.ID, instance.Status)
			lines = append(lines, "- "+label)
		}
	}
	return strings.Join(lines, "\n")
}

func (s *statusScreen) findMCPInstance() (MCPInstance, bool) {
	for _, instance := range s.service.MCPInstances() {
		if instance.ID == s.selectedID {
			return instance, true
		}
	}
	return MCPInstance{}, false
}

// findInspectInstance returns the selected ingest instance, if any.
func (s *statusScreen) findInspectInstance() (InspectInstance, bool) {
	for _, instance := range s.service.InspectInstances() {
		if instance.ID == s.selectedIngestID {
			return instance, true
		}
	}
	return InspectInstance{}, false
}

// resetForm rebuilds the status form to clear completion state and refresh options.
func (s *statusScreen) resetForm() tea.Cmd {
	s.buildForm()
	if s.form == nil {
		return nil
	}
	return s.form.Init()
}
