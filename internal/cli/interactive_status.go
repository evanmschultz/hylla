// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"fmt"
	"sort"
	"strings"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"
)

// statusAction identifies actions in the status view.
type statusAction string

const (
	// statusActionBack returns to the main menu.
	statusActionBack statusAction = "back"
	// statusActionViewLogs opens MCP logs.
	statusActionViewLogs statusAction = "view-logs"
	// statusActionStopMCP stops an MCP server.
	statusActionStopMCP statusAction = "stop-mcp"
)

// showStatus renders the status view and performs the selected action.
func (s *interactiveSession) showStatus(ctx context.Context) error {
	if s == nil {
		return fmt.Errorf("interactive session is nil")
	}
	dgraphLines := renderDgraphStatus(ctx)
	mcpLines, mcpOptions := s.renderMCPStatus()
	description := menuDescription(
		"",
		append(append([]string{"- Dgraph containers:"}, dgraphLines...), append([]string{"- MCP servers:"}, mcpLines...)...),
		"",
	)
	action := statusActionBack
	selectedID := ""
	form := huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[statusAction]().
				Title("Running instances").
				Description(description).
				Options(statusActionOptions()...).
				Value(&action),
		),
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Select MCP server").
				Options(mcpOptions...).
				Value(&selectedID),
		).WithHideFunc(func() bool {
			return action == statusActionBack || len(mcpOptions) == 0
		}),
	).WithShowHelp(false)

	model := newMenuModel(form)
	finalModel, err := runMenuProgram(model)
	if err != nil {
		if errors.Is(err, tea.ErrInterrupted) {
			return huh.ErrUserAborted
		}
		return err
	}
	finalMenu, ok := finalModel.(*menuModel)
	if !ok {
		return fmt.Errorf("interactive menu returned unexpected model")
	}
	if finalMenu.aborted || finalMenu.form.State != huh.StateCompleted {
		return huh.ErrUserAborted
	}

	switch action {
	case statusActionBack:
		return nil
	case statusActionViewLogs:
		instance := s.findMCPInstance(selectedID)
		if instance == nil {
			return fmt.Errorf("mcp instance %q not found", selectedID)
		}
		return s.showMCPLogs(ctx, instance)
	case statusActionStopMCP:
		instance := s.findMCPInstance(selectedID)
		if instance == nil {
			return fmt.Errorf("mcp instance %q not found", selectedID)
		}
		return instance.stop(ctx)
	default:
		return fmt.Errorf("unknown status action %q", action)
	}
}

// renderDgraphStatus formats docker status lines for Dgraph containers.
func renderDgraphStatus(ctx context.Context) []string {
	statuses, err := listDgraphContainersFn(ctx)
	if err != nil {
		return []string{fmt.Sprintf("- Docker status unavailable (%v).", err)}
	}
	if len(statuses) == 0 {
		return []string{"- No Dgraph containers found."}
	}
	lines := make([]string, 0, len(statuses))
	for _, status := range statuses {
		label := status.Name
		if status.Status != "" {
			label = fmt.Sprintf("%s (%s)", label, status.Status)
		}
		if status.Ports != "" {
			ports := formatDgraphPorts(status.Ports)
			if ports == "" {
				ports = status.Ports
			}
			label = fmt.Sprintf("%s - %s", label, ports)
		}
		lines = append(lines, "- "+label)
	}
	return lines
}

// renderMCPStatus returns status lines and select options for MCP servers.
func (s *interactiveSession) renderMCPStatus() ([]string, []huh.Option[string]) {
	if s == nil {
		return []string{"- No MCP servers running."}, nil
	}
	lines := make([]string, 0, len(s.mcpServers))
	options := make([]huh.Option[string], 0, len(s.mcpServers))
	for _, instance := range s.mcpServers {
		if instance == nil {
			continue
		}
		status := instance.status()
		label := fmt.Sprintf("%s (%s)", instance.ID, status)
		if strings.TrimSpace(instance.ListenAddr) != "" {
			label = fmt.Sprintf("%s - %s%s", label, instance.ListenAddr, instance.Endpoint)
		}
		lines = append(lines, "- "+label)
		options = append(options, huh.NewOption(label, instance.ID))
	}
	if len(lines) == 0 {
		lines = append(lines, "- No MCP servers running.")
	}
	sort.Slice(options, func(i, j int) bool {
		return options[i].Value < options[j].Value
	})
	return lines, options
}

// statusActionOptions builds select options for the status menu.
func statusActionOptions() []huh.Option[statusAction] {
	return []huh.Option[statusAction]{
		huh.NewOption("Back to main menu", statusActionBack),
		huh.NewOption("View MCP logs", statusActionViewLogs),
		huh.NewOption("Stop MCP server", statusActionStopMCP),
	}
}

// findMCPInstance locates an MCP instance by ID.
func (s *interactiveSession) findMCPInstance(id string) *mcpInstance {
	if s == nil {
		return nil
	}
	id = strings.TrimSpace(id)
	for _, instance := range s.mcpServers {
		if instance == nil {
			continue
		}
		if instance.ID == id {
			return instance
		}
	}
	return nil
}
