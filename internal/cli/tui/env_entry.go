// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"
	"os"
	"sort"
	"strings"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"
)

// envEntryScreen captures API key input for .env.
type envEntryScreen struct {
	service       Service
	step          int
	form          *huh.Form
	width         int
	keyName       string
	customKeyName string
	value         string
	useEnv        bool
}

func newEnvEntryScreen(service Service) screen {
	screen := &envEntryScreen{service: service}
	screen.buildKeyForm()
	return screen
}

func (e *envEntryScreen) ID() screenID {
	return screenEnvEntry
}

func (e *envEntryScreen) Init() tea.Cmd {
	if e.form == nil {
		return nil
	}
	return e.form.Init()
}

func (e *envEntryScreen) SetSize(width, height int) {
	e.width = width
	e.applyFormWidth()
	_ = height
}

func (e *envEntryScreen) Help() string {
	return renderHelpLine(e.width, keyUpDownMove, keyEnterSelect, keyEscBack, keyCtrlCQuit)
}

func (e *envEntryScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	if e.form == nil {
		return e, nil
	}
	form, cmd := e.form.Update(msg)
	if updated, ok := form.(*huh.Form); ok {
		e.form = updated
	}
	if e.form.State == huh.StateCompleted {
		switch e.step {
		case 0:
			if e.keyName == "custom" {
				e.keyName = strings.TrimSpace(e.customKeyName)
			}
			if e.keyName == "" {
				resetCmd := e.resetFormForStep(0)
				return e, tea.Batch(
					resetCmd,
					openModalCmd(newErrorModal(
						"Missing env var",
						[]string{"Enter a valid environment variable name."},
						"env-missing",
					)),
				)
			}
			existing := strings.TrimSpace(os.Getenv(e.keyName))
			if existing != "" {
				e.step = 1
				e.buildUseExistingForm()
				return e, e.form.Init()
			}
			e.step = 2
			e.buildValueForm()
			return e, e.form.Init()
		case 1:
			if e.useEnv {
				resetCmd := e.resetFormForStep(0)
				return e, tea.Batch(
					resetCmd,
					openModalCmd(newErrorModal(
						"Using existing key",
						[]string{fmt.Sprintf("Using %s from your environment.", e.keyName)},
						"env-use",
					)),
				)
			}
			e.step = 2
			e.buildValueForm()
			return e, e.form.Init()
		case 2:
			if err := e.service.UpsertEnvEntry(e.keyName, e.value); err != nil {
				resetCmd := e.resetFormForStep(2)
				return e, tea.Batch(
					resetCmd,
					openModalCmd(newErrorModal(
						"Failed to save key",
						[]string{err.Error()},
						"env-error",
					)),
				)
			}
			resetCmd := e.resetFormForStep(0)
			return e, tea.Batch(
				resetCmd,
				openModalCmd(newErrorModal(
					"Saved key",
					[]string{fmt.Sprintf("Saved %s to .hylla/.env.", e.keyName)},
					"env-saved",
				)),
			)
		}
	}
	return e, cmd
}

func (e *envEntryScreen) View() string {
	if e.form == nil {
		return ""
	}
	return screenFrameStyle().Render(strings.TrimRight(e.form.View(), "\n"))
}

// applyFormWidth constrains the environment-entry form to the framed content width.
func (e *envEntryScreen) applyFormWidth() {
	if e == nil || e.form == nil || e.width <= 0 {
		return
	}
	e.form.WithWidth(screenFrameContentWidth(e.width))
}

func (e *envEntryScreen) buildKeyForm() {
	options := []huh.Option[string]{}
	config := e.service.Config()
	seen := map[string]struct{}{}
	for _, provider := range config.Providers {
		if strings.TrimSpace(provider.APIKeyEnv) == "" {
			continue
		}
		if _, ok := seen[provider.APIKeyEnv]; ok {
			continue
		}
		seen[provider.APIKeyEnv] = struct{}{}
		options = append(options, huh.NewOption(provider.APIKeyEnv, provider.APIKeyEnv))
	}
	sort.Slice(options, func(i, j int) bool { return options[i].Value < options[j].Value })
	if len(options) == 0 {
		e.keyName = ""
	}
	options = append(options, huh.NewOption("Custom...", "custom"))
	e.form = huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Select an API key variable").
				Options(options...).
				Value(&e.keyName),
		).
			Title("API keys").
			Description("Keys are stored in .hylla/.env and loaded on startup."),
		huh.NewGroup(
			huh.NewInput().
				Title("Custom env var name").
				Value(&e.customKeyName),
		).WithHideFunc(func() bool {
			return e.keyName != "custom"
		}),
	).WithShowHelp(false).WithShowErrors(false)
	e.applyFormWidth()
}

func (e *envEntryScreen) buildUseExistingForm() {
	e.useEnv = true
	e.form = huh.NewForm(
		huh.NewGroup(
			huh.NewConfirm().
				Title(fmt.Sprintf("Use existing %s?", e.keyName)).
				Affirmative("Yes, use it").
				Negative("No, enter a new value").
				Value(&e.useEnv),
		),
	).WithShowHelp(false).WithShowErrors(false)
	e.applyFormWidth()
}

func (e *envEntryScreen) buildValueForm() {
	e.value = ""
	e.form = huh.NewForm(
		huh.NewGroup(
			huh.NewInput().
				Title(fmt.Sprintf("Enter %s value", e.keyName)).
				EchoMode(huh.EchoModePassword).
				Value(&e.value),
		),
	).WithShowHelp(false).WithShowErrors(false)
	e.applyFormWidth()
}

// resetFormForStep rebuilds the form for a specific step.
func (e *envEntryScreen) resetFormForStep(step int) tea.Cmd {
	e.step = step
	switch e.step {
	case 1:
		e.buildUseExistingForm()
	case 2:
		e.buildValueForm()
	default:
		e.buildKeyForm()
	}
	if e.form == nil {
		return nil
	}
	return e.form.Init()
}
