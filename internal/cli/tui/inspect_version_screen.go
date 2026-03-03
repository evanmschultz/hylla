// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"strings"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"
)

type inspectVersionStep int

const (
	inspectVersionSelect inspectVersionStep = iota
	inspectVersionCustomRef
	inspectVersionCommit
	inspectVersionConfirm
)

// inspectVersionScreen collects repo ref selection for GitHub ingests.
type inspectVersionScreen struct {
	service            Service
	plan               InspectPlan
	info               RepoVersionOptions
	width              int
	height             int
	requestedRef       string
	requestedIsVersion bool
	step               inspectVersionStep
	form               *huh.Form
	choice             string
	customRef          string
	commitRef          string
	useLatest          bool
}

// newInspectVersionScreen constructs a repo version selection screen.
func newInspectVersionScreen(service Service, plan InspectPlan, info RepoVersionOptions, requestedRef string, requestedIsVersion bool) screen {
	screen := &inspectVersionScreen{
		service:            service,
		plan:               plan,
		info:               info,
		requestedRef:       strings.TrimSpace(requestedRef),
		requestedIsVersion: requestedIsVersion,
	}
	screen.step = inspectVersionSelect
	if !info.Versioned {
		screen.step = inspectVersionCommit
	} else if screen.requestedRef != "" && strings.TrimSpace(info.LatestRelease) != "" && strings.TrimSpace(info.LatestRelease) != screen.requestedRef {
		screen.step = inspectVersionConfirm
	}
	screen.buildForm()
	return screen
}

func (i *inspectVersionScreen) ID() screenID { return screenInspect }

func (i *inspectVersionScreen) Init() tea.Cmd {
	if i.form == nil {
		return nil
	}
	return i.form.Init()
}

func (i *inspectVersionScreen) SetSize(width, height int) {
	i.width = width
	i.height = height
	i.applyFormSize()
}

func (i *inspectVersionScreen) Help() string {
	return renderHelpLine(i.width, keyUpDownMove, keyEnterSelect, keyEscBack, keyCtrlCQuit)
}

func (i *inspectVersionScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	if i.form == nil {
		return i, nil
	}
	form, cmd := i.form.Update(msg)
	if updated, ok := form.(*huh.Form); ok {
		i.form = updated
	}
	if i.form.State == huh.StateCompleted {
		switch i.step {
		case inspectVersionSelect:
			return i.handleSelect()
		case inspectVersionCustomRef:
			return i.handleCustomRef()
		case inspectVersionCommit:
			return i.handleCommit()
		case inspectVersionConfirm:
			return i.handleConfirm()
		}
	}
	return i, cmd
}

func (i *inspectVersionScreen) View() string {
	if i.form == nil {
		return ""
	}
	return screenFrameStyle().Render(strings.TrimRight(i.form.View(), "\n"))
}

// applyFormSize constrains the inspect-version form to framed content dimensions.
func (i *inspectVersionScreen) applyFormSize() {
	if i == nil || i.form == nil || i.width <= 0 || i.height <= 0 {
		return
	}
	i.form.WithWidth(screenFrameContentWidth(i.width))
	i.form.WithHeight(screenFrameContentHeight(i.height))
}

func (i *inspectVersionScreen) buildForm() {
	switch i.step {
	case inspectVersionCommit:
		i.buildCommitForm()
	case inspectVersionCustomRef:
		i.buildCustomRefForm()
	case inspectVersionConfirm:
		i.buildConfirmForm()
	default:
		i.buildSelectForm()
	}
	i.applyFormSize()
}

func (i *inspectVersionScreen) buildSelectForm() {
	options := make([]huh.Option[string], 0, 4)
	if release := strings.TrimSpace(i.info.LatestRelease); release != "" {
		options = append(options, huh.NewOption(fmt.Sprintf("Latest release (%s)", release), "latest-release"))
	}
	if tag := strings.TrimSpace(i.info.LatestSemver); tag != "" && tag != strings.TrimSpace(i.info.LatestRelease) {
		options = append(options, huh.NewOption(fmt.Sprintf("Latest tag (%s)", tag), "latest-tag"))
	}
	options = append(options, huh.NewOption("HEAD (default branch)", "head"))
	options = append(options, huh.NewOption("Custom ref...", "custom"))
	i.form = huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Select the repo version to ingest").
				Options(options...).
				Value(&i.choice),
		).
			Title("Repo version").
			Description("Pick a release, tag, or ref for this ingest."),
	).WithShowHelp(false).WithShowErrors(false)
}

func (i *inspectVersionScreen) buildCustomRefForm() {
	i.form = huh.NewForm(
		huh.NewGroup(
			huh.NewInput().
				Title("Enter a git ref (tag/branch/commit)").
				Value(&i.customRef),
		).
			Title("Custom ref").
			Description("Use a tag, branch, or commit hash."),
	).WithShowHelp(false).WithShowErrors(false)
}

func (i *inspectVersionScreen) buildCommitForm() {
	i.form = huh.NewForm(
		huh.NewGroup(
			huh.NewInput().
				Title("Enter a git commit hash").
				Description("This repo does not publish semver tags; module version will be recorded as 0.").
				Validate(validateCommitHash).
				Value(&i.commitRef),
		).
			Title("Commit hash").
			Description("Semver tags are unavailable, so a commit hash is required."),
	).WithShowHelp(false).WithShowErrors(false)
}

func (i *inspectVersionScreen) buildConfirmForm() {
	latest := strings.TrimSpace(i.info.LatestRelease)
	i.useLatest = false
	i.form = huh.NewForm(
		huh.NewGroup(
			huh.NewConfirm().
				Title(fmt.Sprintf("Latest GitHub release is %s. Use it instead of %s?", latest, i.requestedRef)).
				Affirmative("Use latest release").
				Negative("Keep requested ref").
				Value(&i.useLatest),
		).
			Title("Use latest release?"),
	).WithShowHelp(false).WithShowErrors(false)
}

func (i *inspectVersionScreen) handleSelect() (screen, tea.Cmd) {
	switch strings.TrimSpace(i.choice) {
	case "latest-release":
		i.plan.Version = strings.TrimSpace(i.info.LatestRelease)
		i.plan.Ref = ""
	case "latest-tag":
		i.plan.Version = strings.TrimSpace(i.info.LatestSemver)
		i.plan.Ref = ""
	case "head":
		i.plan.Ref = "HEAD"
		i.plan.Version = ""
	case "custom":
		i.step = inspectVersionCustomRef
		i.buildForm()
		return i, i.form.Init()
	default:
		resetCmd := i.resetForm()
		return i, tea.Batch(
			resetCmd,
			openModalCmd(newErrorModal(
				"Select a version",
				[]string{"Choose a version or ref to continue."},
				"inspect-version",
			)),
		)
	}
	return i, i.startInspect()
}

func (i *inspectVersionScreen) handleCustomRef() (screen, tea.Cmd) {
	ref := strings.TrimSpace(i.customRef)
	if ref == "" {
		resetCmd := i.resetForm()
		return i, tea.Batch(
			resetCmd,
			openModalCmd(newErrorModal(
				"Missing ref",
				[]string{"Enter a tag, branch, or commit hash to continue."},
				"inspect-ref",
			)),
		)
	}
	i.plan.Ref = ref
	i.plan.Version = ""
	return i, i.startInspect()
}

func (i *inspectVersionScreen) handleCommit() (screen, tea.Cmd) {
	ref := strings.TrimSpace(i.commitRef)
	if ref == "" {
		resetCmd := i.resetForm()
		return i, tea.Batch(
			resetCmd,
			openModalCmd(newErrorModal(
				"Missing commit",
				[]string{"Enter a commit hash to continue."},
				"inspect-commit",
			)),
		)
	}
	i.plan.Ref = ref
	i.plan.Version = ""
	return i, i.startInspect()
}

func (i *inspectVersionScreen) handleConfirm() (screen, tea.Cmd) {
	if i.useLatest {
		i.plan.Version = strings.TrimSpace(i.info.LatestRelease)
		i.plan.Ref = ""
		return i, i.startInspect()
	}
	if i.requestedIsVersion {
		i.plan.Version = strings.TrimSpace(i.requestedRef)
		i.plan.Ref = ""
	} else {
		i.plan.Ref = strings.TrimSpace(i.requestedRef)
		i.plan.Version = ""
	}
	return i, i.startInspect()
}

func (i *inspectVersionScreen) startInspect() tea.Cmd {
	instance, err := i.service.StartInspect(context.Background(), i.plan)
	if err != nil {
		resetCmd := i.resetForm()
		return tea.Batch(
			resetCmd,
			openModalCmd(newErrorModal(
				"Ingest failed",
				[]string{err.Error()},
				"inspect-error",
			)),
		)
	}
	if instance == nil {
		resetCmd := i.resetForm()
		return tea.Batch(
			resetCmd,
			openModalCmd(newErrorModal(
				"Ingest failed",
				[]string{"inspect did not start"},
				"inspect-error",
			)),
		)
	}
	return selectWorkspaceProcessCmd("ingest", instance.ID)
}

// resetForm rebuilds the current version form to clear completion state.
func (i *inspectVersionScreen) resetForm() tea.Cmd {
	i.buildForm()
	if i.form == nil {
		return nil
	}
	return i.form.Init()
}
