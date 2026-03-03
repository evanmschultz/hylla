// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"strings"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"
)

type dgraphScreen struct {
	service  Service
	form     *huh.Form
	width    int
	name     string
	grpcPort string
	httpPort string
	image    string
	volume   string
}

func newDgraphScreen(service Service) screen {
	screen := &dgraphScreen{service: service}
	if service != nil {
		defaults := service.DgraphDefaults()
		screen.name = defaults.Name
		if defaults.GRPCPort != 0 {
			screen.grpcPort = fmt.Sprintf("%d", defaults.GRPCPort)
		}
		if defaults.HTTPPort != 0 {
			screen.httpPort = fmt.Sprintf("%d", defaults.HTTPPort)
		}
		screen.image = defaults.Image
		screen.volume = defaults.Volume
	}
	screen.buildForm()
	return screen
}

func (d *dgraphScreen) ID() screenID { return screenDgraph }

func (d *dgraphScreen) Init() tea.Cmd {
	if d.form == nil {
		return nil
	}
	return d.form.Init()
}

func (d *dgraphScreen) SetSize(width, height int) {
	d.width = width
	d.applyFormWidth()
	_ = height
}

func (d *dgraphScreen) Help() string {
	return renderHelpLine(d.width, keyUpDownMove, keyEnterSelect, keyEscBack, keyCtrlCQuit)
}

func (d *dgraphScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	if d.form == nil {
		return d, nil
	}
	form, cmd := d.form.Update(msg)
	if updated, ok := form.(*huh.Form); ok {
		d.form = updated
	}
	if d.form.State == huh.StateCompleted {
		work := func() (tea.Cmd, error) {
			err := d.service.StartDgraph(context.Background(), DgraphStartOptions{
				Name:     strings.TrimSpace(d.name),
				GRPCPort: parsePort(d.grpcPort),
				HTTPPort: parsePort(d.httpPort),
				Image:    strings.TrimSpace(d.image),
				Volume:   strings.TrimSpace(d.volume),
			})
			if err != nil {
				return nil, err
			}
			return popScreenCmd(), nil
		}
		resetCmd := d.resetForm()
		return d, tea.Batch(
			resetCmd,
			replaceScreenCmd(newWorkScreen("Starting Dgraph", "Launching container...", work)),
		)
	}
	return d, cmd
}

func (d *dgraphScreen) View() string {
	if d.form == nil {
		return ""
	}
	return screenFrameStyle().Render(strings.TrimRight(d.form.View(), "\n"))
}

// applyFormWidth constrains the Dgraph form to the framed content width.
func (d *dgraphScreen) applyFormWidth() {
	if d == nil || d.form == nil || d.width <= 0 {
		return
	}
	d.form.WithWidth(screenFrameContentWidth(d.width))
}

func (d *dgraphScreen) buildForm() {
	description := fmt.Sprintf(
		"Defaults:\n- Name: %s\n- gRPC port: %s\n- HTTP port: %s\n- Image: %s\n- Volume: %s\n\nTip: change the name and ports to run multiple Dgraph instances.",
		strings.TrimSpace(d.name),
		strings.TrimSpace(d.grpcPort),
		strings.TrimSpace(d.httpPort),
		strings.TrimSpace(d.image),
		strings.TrimSpace(d.volume),
	)
	d.form = huh.NewForm(
		huh.NewGroup(
			huh.NewInput().Title("Container name").Value(&d.name),
			huh.NewInput().Title("gRPC port").Value(&d.grpcPort),
			huh.NewInput().Title("HTTP port").Value(&d.httpPort),
			huh.NewInput().Title("Docker image").Value(&d.image),
			huh.NewInput().Title("Docker volume").Value(&d.volume),
		).
			Title("Dgraph Docker settings").
			Description(description),
	).WithShowHelp(false).WithShowErrors(false)
	d.applyFormWidth()
}

// resetForm rebuilds the Dgraph form to clear completion state.
func (d *dgraphScreen) resetForm() tea.Cmd {
	d.buildForm()
	if d.form == nil {
		return nil
	}
	return d.form.Init()
}
