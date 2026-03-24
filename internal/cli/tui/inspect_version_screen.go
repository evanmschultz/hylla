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
	inspectVersionBranch
	inspectVersionVersion
	inspectVersionCommit
	inspectVersionConfirm
)

const (
	inspectVersionAllModulesChoice     = "__latest_all_modules__"
	inspectVersionBranchHeadChoice     = "__branch_head__"
	inspectVersionCurrentPackageChoice = "__current_package_version__"
)

// inspectVersionScreen collects artifact ref selection for GitHub ingests.
type inspectVersionScreen struct {
	service            Service
	plan               InspectPlan
	info               RepoVersionOptions
	width              int
	height             int
	requestedRef       string
	requestedIsVersion bool
	step               inspectVersionStep
	stepHistory        []inspectVersionStep
	form               *huh.Form
	choice             string
	customRef          string
	commitRef          string
	useLatest          bool
	commitChoice       string
	commitOptions      []RepoCommitOption
	commitLimit        int
	customRefIsVersion bool
	customRefIsBranch  bool
	afterSelect        func(InspectPlan) tea.Cmd
}

// newInspectVersionScreen constructs an artifact version selection screen.
func newInspectVersionScreen(service Service, plan InspectPlan, info RepoVersionOptions, requestedRef string, requestedIsVersion bool) screen {
	return newInspectVersionScreenWithNext(service, plan, info, requestedRef, requestedIsVersion, nil)
}

// newInspectVersionScreenWithNext constructs an artifact version selection screen with a post-selection callback.
func newInspectVersionScreenWithNext(service Service, plan InspectPlan, info RepoVersionOptions, requestedRef string, requestedIsVersion bool, afterSelect func(InspectPlan) tea.Cmd) screen {
	screen := &inspectVersionScreen{
		service:            service,
		plan:               plan,
		info:               info,
		requestedRef:       strings.TrimSpace(requestedRef),
		requestedIsVersion: requestedIsVersion,
		commitOptions:      append([]RepoCommitOption(nil), info.CommitOptions...),
		commitLimit:        5,
		afterSelect:        afterSelect,
	}
	if len(screen.info.BranchOptions) == 0 {
		fallbackBranch := strings.TrimSpace(screen.info.DefaultBranch)
		if fallbackBranch == "" {
			fallbackBranch = "HEAD"
		}
		screen.info.BranchOptions = []RepoBranchOption{
			{Name: fallbackBranch, Display: fallbackBranchDisplay(fallbackBranch)},
		}
		if !strings.EqualFold(fallbackBranch, "HEAD") {
			screen.info.DefaultBranch = fallbackBranch
		}
	}
	screen.step = inspectVersionBranch
	branch := strings.TrimSpace(plan.Branch)
	if branch == "" {
		branch = strings.TrimSpace(info.DefaultBranch)
	}
	if branch == "" && len(info.BranchOptions) > 0 {
		branch = strings.TrimSpace(info.BranchOptions[0].Name)
	}
	if strings.TrimSpace(screen.info.DefaultBranch) == "" && !strings.EqualFold(branch, "HEAD") {
		screen.info.DefaultBranch = branch
	}
	screen.choice = branch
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
		case inspectVersionBranch:
			return i.handleBranch()
		case inspectVersionSelect:
			return i.handleSelect()
		case inspectVersionCustomRef:
			return i.handleCustomRef()
		case inspectVersionVersion:
			return i.handleVersion()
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
	case inspectVersionBranch:
		i.buildBranchForm()
	case inspectVersionVersion:
		i.buildVersionForm()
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

// transitionToStep records one forward step transition for exact reverse Esc navigation.
func (i *inspectVersionScreen) transitionToStep(next inspectVersionStep) {
	if i == nil {
		return
	}
	if i.step == next {
		return
	}
	i.stepHistory = append(i.stepHistory, i.step)
	i.step = next
}

// popPreviousStep restores the previous picker step when one forward transition exists.
func (i *inspectVersionScreen) popPreviousStep() bool {
	if i == nil {
		return false
	}
	if len(i.stepHistory) == 0 {
		return false
	}
	last := len(i.stepHistory) - 1
	i.step = i.stepHistory[last]
	i.stepHistory = i.stepHistory[:last]
	return true
}

func (i *inspectVersionScreen) buildBranchForm() {
	options := make([]huh.Option[string], 0, len(i.info.BranchOptions)+1)
	for _, branch := range i.info.BranchOptions {
		name := strings.TrimSpace(branch.Name)
		if name == "" {
			continue
		}
		display := strings.TrimSpace(branch.Display)
		if display == "" {
			display = name
		}
		options = append(options, huh.NewOption(display, name))
	}
	options = append(options, huh.NewOption("Enter branch manually", "__manual_branch__"))
	if strings.TrimSpace(i.choice) == "" && len(i.info.BranchOptions) > 0 {
		i.choice = strings.TrimSpace(i.info.BranchOptions[0].Name)
	}
	if strings.TrimSpace(i.choice) == "" {
		i.choice = "HEAD"
	}
	i.form = huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Select a branch").
				Options(options...).
				Value(&i.choice),
		).
			Title("Branch selection").
			Description("Choose the branch lineage for this ingest."),
	).WithShowHelp(false).WithShowErrors(false)
}

func (i *inspectVersionScreen) buildSelectForm() {
	options := make([]huh.Option[string], 0, 4)
	if currentPackageVersion := strings.TrimSpace(i.info.CurrentPackageVersion); currentPackageVersion != "" {
		options = append(options, huh.NewOption(fmt.Sprintf("Current package version (%s)", currentPackageVersion), "current-package-version"))
	} else if release := strings.TrimSpace(i.info.LatestRelease); release != "" {
		options = append(options, huh.NewOption(fmt.Sprintf("Latest release (%s)", release), "latest-release"))
	}
	if tag := strings.TrimSpace(i.info.LatestSemver); shouldOfferLatestTagOption(tag, i.info.LatestRelease, i.info.CurrentPackageVersion) {
		options = append(options, huh.NewOption(fmt.Sprintf("Latest tag (%s)", tag), "latest-tag"))
	}
	headLabel := "HEAD (default branch)"
	if strings.TrimSpace(i.info.DefaultBranch) == "" {
		headLabel = "HEAD (current checkout)"
	}
	options = append(options, huh.NewOption(headLabel, "head"))
	options = append(options, huh.NewOption("Custom ref...", "custom"))
	i.form = huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Select the artifact version to ingest").
				Options(options...).
				Value(&i.choice),
		).
			Title("Artifact version").
			Description("Pick the current package version, branch head, or another ref for this artifact ingest."),
	).WithShowHelp(false).WithShowErrors(false)
}

func (i *inspectVersionScreen) buildVersionForm() {
	options := make([]huh.Option[string], 0, len(i.info.VersionOptions)+5)
	options = append(options, huh.NewOption(i.branchHeadOptionLabel(), inspectVersionBranchHeadChoice))
	if currentPackageVersion := strings.TrimSpace(i.info.CurrentPackageVersion); currentPackageVersion != "" {
		options = append(options, huh.NewOption(
			fmt.Sprintf("Current package version (%s)", currentPackageVersion),
			inspectVersionCurrentPackageChoice,
		))
	}
	if count := len(i.info.ModuleLatestOptions); count > 1 {
		options = append(options, huh.NewOption(
			fmt.Sprintf("Use latest package version for each module (%d modules)", count),
			inspectVersionAllModulesChoice,
		))
	}
	for _, version := range i.info.VersionOptions {
		tag := strings.TrimSpace(version.Version)
		if tag == "" {
			continue
		}
		display := strings.TrimSpace(version.Display)
		if display == "" {
			display = tag
		}
		if tag == strings.TrimSpace(i.info.CurrentPackageVersion) {
			display = strings.TrimSpace(display + "  current package version")
		}
		options = append(options, huh.NewOption(display, "version:"+tag))
	}
	options = append(options, huh.NewOption("Use commit hash instead", "__use_commit__"))
	options = append(options, huh.NewOption("Enter version tag manually", "__manual_version__"))
	if strings.TrimSpace(i.commitChoice) == "" {
		if i.shouldDefaultVersionChoiceToBranchHead() {
			i.commitChoice = inspectVersionBranchHeadChoice
		} else if len(i.info.ModuleLatestOptions) > 1 {
			i.commitChoice = inspectVersionAllModulesChoice
		} else if strings.TrimSpace(i.info.CurrentPackageVersion) != "" {
			i.commitChoice = inspectVersionCurrentPackageChoice
		} else {
			for _, version := range i.info.VersionOptions {
				tag := strings.TrimSpace(version.Version)
				if tag != "" {
					i.commitChoice = "version:" + tag
					break
				}
			}
		}
	}
	i.form = huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Select a version tag").
				Options(options...).
				Value(&i.commitChoice),
		).
			Title("Version selection").
			Description(i.versionSelectionDescription()),
	).WithShowHelp(false).WithShowErrors(false)
}

// versionSelectionDescription describes the default action for the current version picker state.
func (i *inspectVersionScreen) versionSelectionDescription() string {
	if i == nil {
		return "Choose branch head, the current package version, or switch to commit history."
	}
	if i.shouldDefaultVersionChoiceToBranchHead() {
		return "Defaults to branch head for the selected non-default branch."
	}
	if strings.TrimSpace(i.info.CurrentPackageVersion) != "" && len(i.info.ModuleLatestOptions) > 1 {
		return "Choose branch head, the current package version, the latest package version for each module, or a specific version tag."
	}
	if strings.TrimSpace(i.info.CurrentPackageVersion) != "" {
		return "Choose branch head, the current package version, a specific version tag, or switch to commit history."
	}
	if len(i.info.ModuleLatestOptions) > 1 {
		return "Choose branch head, the latest package version for each module, or a specific version tag."
	}
	return "Choose branch head, a version tag, or switch to commit history."
}

func (i *inspectVersionScreen) buildCustomRefForm() {
	title := "Enter a git commit hash"
	description := "Use a commit hash, or go back to choose from git log."
	validate := validateCommitHash
	if i.customRefIsBranch {
		title = "Enter a branch name"
		description = "Use a branch like main or release/v1."
		validate = nil
	} else if i.customRefIsVersion {
		title = "Enter a semver version tag"
		description = "Use a version like v1.2.3."
		validate = validateSemverVersionTag
	}
	input := huh.NewInput().
		Title(title).
		Value(&i.customRef)
	if validate != nil {
		input = input.Validate(validate)
	}
	i.form = huh.NewForm(
		huh.NewGroup(
			input,
		).
			Title("Custom ref").
			Description(description),
	).WithShowHelp(false).WithShowErrors(false)
}

func (i *inspectVersionScreen) buildCommitForm() {
	if len(i.commitOptions) == 0 && i.service != nil {
		options, err := i.service.ResolveRepoCommits(context.Background(), i.plan.SourceURL, i.plan.RunID, i.plan.Branch, i.commitLimit)
		if err == nil {
			i.commitOptions = append([]RepoCommitOption(nil), options...)
		}
	}
	options := make([]huh.Option[string], 0, len(i.commitOptions)+4)
	for _, commit := range i.commitOptions {
		hash := strings.TrimSpace(commit.Hash)
		if hash == "" {
			continue
		}
		display := strings.TrimSpace(commit.Display)
		if display == "" {
			display = hash
		}
		options = append(options, huh.NewOption(display, "commit:"+hash))
	}
	if len(i.info.VersionOptions) > 0 {
		options = append(options, huh.NewOption("Use version tag instead", "__use_version__"))
	}
	if len(i.commitOptions) > 0 {
		options = append(options, huh.NewOption("Show 5 more commits", "more"))
	}
	options = append(options, huh.NewOption("Enter commit hash manually", "__manual_commit__"))
	if strings.TrimSpace(i.commitChoice) == "" {
		for _, commit := range i.commitOptions {
			hash := strings.TrimSpace(commit.Hash)
			if hash != "" {
				i.commitChoice = "commit:" + hash
				break
			}
		}
	}
	i.form = huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Select a commit hash").
				Options(options...).
				Value(&i.commitChoice),
		).
			Title("Commit selection").
			Description(fmt.Sprintf("Showing latest %d commit(s).", max(5, i.commitLimit))),
	).WithShowHelp(false).WithShowErrors(false)
}

// reloadBranchInfo refreshes branch-scoped tag and commit picker metadata after branch selection changes.
func (i *inspectVersionScreen) reloadBranchInfo(branch string) error {
	if i == nil {
		return nil
	}
	branch = strings.TrimSpace(branch)
	if branch == "" {
		return fmt.Errorf("branch is empty")
	}
	currentBranch := strings.TrimSpace(i.plan.Branch)
	if currentBranch == "" {
		currentBranch = strings.TrimSpace(i.info.DefaultBranch)
	}
	i.plan.Branch = branch
	i.plan.Ref = ""
	i.plan.Version = ""
	i.plan.BatchVersions = nil
	if strings.EqualFold(branch, currentBranch) &&
		(len(i.info.VersionOptions) > 0 || len(i.info.CommitOptions) > 0 || len(i.info.ModuleLatestOptions) > 0 || strings.TrimSpace(i.info.LatestSemver) != "") {
		i.commitOptions = append([]RepoCommitOption(nil), i.info.CommitOptions...)
		i.commitChoice = ""
		i.commitRef = ""
		return nil
	}
	if i.service == nil {
		i.commitOptions = append([]RepoCommitOption(nil), i.info.CommitOptions...)
		return nil
	}
	info, err := i.service.ResolveRepoVersion(context.Background(), i.plan.SourceURL, i.plan.RunID, branch)
	if err != nil {
		return err
	}
	i.info = info
	i.plan.RunID = strings.TrimSpace(info.RunID)
	i.commitOptions = append([]RepoCommitOption(nil), info.CommitOptions...)
	i.commitChoice = ""
	i.commitRef = ""
	return nil
}

// selectedBranchName returns the currently selected branch name for branch-scoped picker labels.
func (i *inspectVersionScreen) selectedBranchName() string {
	if i == nil {
		return "HEAD"
	}
	branch := strings.TrimSpace(i.plan.Branch)
	if branch == "" {
		branch = strings.TrimSpace(i.choice)
	}
	if branch == "" {
		branch = strings.TrimSpace(i.info.DefaultBranch)
	}
	if branch == "" {
		return "HEAD"
	}
	return branch
}

// branchHeadOptionLabel returns the version-picker label for ingesting the selected branch head directly.
func (i *inspectVersionScreen) branchHeadOptionLabel() string {
	branch := strings.TrimSpace(i.selectedBranchName())
	label := "Use branch head of current checkout"
	if branch != "" && !strings.EqualFold(branch, "HEAD") {
		label = fmt.Sprintf("Use branch head of %s", branch)
	}
	currentPackageVersion := strings.TrimSpace(i.info.CurrentPackageVersion)
	if currentPackageVersion == "" {
		return label
	}
	switch i.info.BranchHeadRelation {
	case RepoVersionHeadRelationSame:
		return fmt.Sprintf("%s (same as current package version %s)", label, currentPackageVersion)
	case RepoVersionHeadRelationAhead:
		return fmt.Sprintf("%s (development, %d commit%s ahead of current package version %s)", label, i.info.BranchHeadAhead, pluralizeCommits(i.info.BranchHeadAhead), currentPackageVersion)
	case RepoVersionHeadRelationBehind:
		return fmt.Sprintf("%s (%d commit%s behind current package version %s)", label, i.info.BranchHeadBehind, pluralizeCommits(i.info.BranchHeadBehind), currentPackageVersion)
	case RepoVersionHeadRelationDiverged:
		return fmt.Sprintf("%s (diverged from current package version %s)", label, currentPackageVersion)
	default:
		return label
	}
}

// shouldDefaultVersionChoiceToBranchHead reports whether branch-head ingest should be the default version-picker choice.
func (i *inspectVersionScreen) shouldDefaultVersionChoiceToBranchHead() bool {
	if i == nil {
		return false
	}
	branch := strings.TrimSpace(i.selectedBranchName())
	if branch == "" || strings.EqualFold(branch, "HEAD") {
		return false
	}
	defaultBranch := strings.TrimSpace(i.info.DefaultBranch)
	if defaultBranch == "" {
		return true
	}
	return !strings.EqualFold(branch, defaultBranch)
}

// fallbackBranchDisplay formats one synthetic branch picker fallback row.
func fallbackBranchDisplay(branch string) string {
	branch = strings.TrimSpace(branch)
	if strings.EqualFold(branch, "HEAD") {
		return "HEAD (current checkout)"
	}
	if branch == "" {
		return "HEAD (current checkout)"
	}
	return branch + " (default)"
}

// advanceFromBranch routes the picker to the first branch-scoped selection step.
func (i *inspectVersionScreen) advanceFromBranch() (screen, tea.Cmd) {
	if len(i.info.VersionOptions) > 0 {
		i.transitionToStep(inspectVersionVersion)
	} else {
		i.transitionToStep(inspectVersionCommit)
	}
	i.buildForm()
	return i, i.form.Init()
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
	case "current-package-version":
		i.plan.BatchVersions = nil
		i.plan.Version = strings.TrimSpace(i.info.CurrentPackageVersion)
		i.plan.Ref = ""
	case "latest-release":
		i.plan.BatchVersions = nil
		i.plan.Version = strings.TrimSpace(i.info.LatestRelease)
		i.plan.Ref = ""
	case "latest-tag":
		i.plan.BatchVersions = nil
		i.plan.Version = strings.TrimSpace(i.info.LatestSemver)
		i.plan.Ref = ""
	case "head":
		i.plan.BatchVersions = nil
		i.plan.Ref = "HEAD"
		i.plan.Version = ""
	case "custom":
		i.transitionToStep(inspectVersionCustomRef)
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

func (i *inspectVersionScreen) handleBranch() (screen, tea.Cmd) {
	branch := strings.TrimSpace(i.choice)
	if branch == "__manual_branch__" {
		i.customRefIsBranch = true
		i.customRefIsVersion = false
		i.customRef = ""
		i.transitionToStep(inspectVersionCustomRef)
		i.buildForm()
		return i, i.form.Init()
	}
	if branch == "" {
		resetCmd := i.resetForm()
		return i, tea.Batch(
			resetCmd,
			openModalCmd(newErrorModal(
				"Missing branch",
				[]string{"Select a branch to continue."},
				"inspect-branch",
			)),
		)
	}
	if err := i.reloadBranchInfo(branch); err != nil {
		resetCmd := i.resetForm()
		return i, tea.Batch(
			resetCmd,
			openModalCmd(newErrorModal(
				"Branch metadata failed",
				[]string{err.Error()},
				"inspect-branch",
			)),
		)
	}
	return i.advanceFromBranch()
}

func (i *inspectVersionScreen) handleVersion() (screen, tea.Cmd) {
	choice := strings.TrimSpace(i.commitChoice)
	switch choice {
	case inspectVersionBranchHeadChoice:
		i.plan.BatchVersions = nil
		i.plan.Ref = ""
		i.plan.Version = ""
		return i, i.startInspect()
	case inspectVersionCurrentPackageChoice:
		i.plan.BatchVersions = nil
		i.plan.Ref = ""
		i.plan.Version = strings.TrimSpace(i.info.CurrentPackageVersion)
		return i, i.startInspect()
	case inspectVersionAllModulesChoice:
		versions := i.selectedLatestModuleVersions()
		if len(versions) == 0 {
			resetCmd := i.resetForm()
			return i, tea.Batch(
				resetCmd,
				openModalCmd(newErrorModal(
					"Missing module versions",
					[]string{"No latest module tags were available for batch ingest."},
					"inspect-version-all-modules",
				)),
			)
		}
		i.plan.BatchVersions = versions
		i.plan.Version = ""
		i.plan.Ref = ""
		return i, i.startInspect()
	case "__use_commit__":
		i.commitChoice = ""
		i.transitionToStep(inspectVersionCommit)
		i.buildForm()
		return i, i.form.Init()
	case "__manual_version__":
		i.customRefIsBranch = false
		i.customRefIsVersion = true
		i.customRef = ""
		i.transitionToStep(inspectVersionCustomRef)
		i.buildForm()
		return i, i.form.Init()
	}
	if strings.HasPrefix(choice, "version:") {
		version := strings.TrimSpace(strings.TrimPrefix(choice, "version:"))
		if err := validateSemverVersionTag(version); err != nil {
			resetCmd := i.resetForm()
			return i, tea.Batch(
				resetCmd,
				openModalCmd(newErrorModal(
					"Invalid version",
					[]string{err.Error()},
					"inspect-version",
				)),
			)
		}
		i.plan.BatchVersions = nil
		i.plan.Version = version
		i.plan.Ref = ""
		return i, i.startInspect()
	}
	resetCmd := i.resetForm()
	return i, tea.Batch(
		resetCmd,
		openModalCmd(newErrorModal(
			"Select a version",
			[]string{"Select a version tag or switch to commit hashes."},
			"inspect-version",
		)),
	)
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
	if i.customRefIsVersion {
		if err := validateSemverVersionTag(ref); err != nil {
			resetCmd := i.resetForm()
			return i, tea.Batch(
				resetCmd,
				openModalCmd(newErrorModal(
					"Invalid version",
					[]string{err.Error()},
					"inspect-ref",
				)),
			)
		}
		i.plan.BatchVersions = nil
		i.plan.Version = ref
		i.plan.Ref = ""
	} else if i.customRefIsBranch {
		if err := i.reloadBranchInfo(ref); err != nil {
			resetCmd := i.resetForm()
			return i, tea.Batch(
				resetCmd,
				openModalCmd(newErrorModal(
					"Branch metadata failed",
					[]string{err.Error()},
					"inspect-ref",
				)),
			)
		}
		i.customRef = ""
		return i.advanceFromBranch()
	} else {
		if err := validateCommitHash(ref); err != nil {
			resetCmd := i.resetForm()
			return i, tea.Batch(
				resetCmd,
				openModalCmd(newErrorModal(
					"Invalid commit",
					[]string{err.Error()},
					"inspect-ref",
				)),
			)
		}
		i.plan.BatchVersions = nil
		i.plan.Ref = ref
		i.plan.Version = ""
	}
	return i, i.startInspect()
}

func (i *inspectVersionScreen) handleCommit() (screen, tea.Cmd) {
	choice := strings.TrimSpace(i.commitChoice)
	if choice == "__use_version__" {
		i.commitChoice = ""
		i.transitionToStep(inspectVersionVersion)
		i.buildForm()
		return i, i.form.Init()
	}
	if strings.HasPrefix(choice, "commit:") {
		ref := strings.TrimSpace(strings.TrimPrefix(choice, "commit:"))
		if err := validateCommitHash(ref); err != nil {
			resetCmd := i.resetForm()
			return i, tea.Batch(
				resetCmd,
				openModalCmd(newErrorModal(
					"Invalid commit",
					[]string{err.Error()},
					"inspect-commit",
				)),
			)
		}
		i.plan.BatchVersions = nil
		i.plan.Ref = ref
		i.plan.Version = ""
		return i, i.startInspect()
	}
	switch choice {
	case "more":
		i.commitLimit += 5
		if i.service != nil {
			options, err := i.service.ResolveRepoCommits(context.Background(), i.plan.SourceURL, i.plan.RunID, i.plan.Branch, i.commitLimit)
			if err != nil {
				resetCmd := i.resetForm()
				return i, tea.Batch(
					resetCmd,
					openModalCmd(newErrorModal(
						"Commit history failed",
						[]string{err.Error()},
						"inspect-commit-history",
					)),
				)
			}
			i.commitOptions = append([]RepoCommitOption(nil), options...)
		}
		i.buildForm()
		return i, i.form.Init()
	case "__manual_commit__":
		i.customRefIsBranch = false
		i.customRefIsVersion = false
		i.customRef = ""
		i.transitionToStep(inspectVersionCustomRef)
		i.buildForm()
		return i, i.form.Init()
	}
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
	i.plan.BatchVersions = nil
	i.plan.Version = ""
	return i, i.startInspect()
}

func (i *inspectVersionScreen) handleConfirm() (screen, tea.Cmd) {
	if i.useLatest {
		i.plan.BatchVersions = nil
		i.plan.Version = strings.TrimSpace(i.info.LatestRelease)
		i.plan.Ref = ""
		return i, i.startInspect()
	}
	if i.requestedIsVersion {
		i.plan.BatchVersions = nil
		i.plan.Version = strings.TrimSpace(i.requestedRef)
		i.plan.Ref = ""
	} else {
		i.plan.BatchVersions = nil
		i.plan.Ref = strings.TrimSpace(i.requestedRef)
		i.plan.Version = ""
	}
	return i, i.startInspect()
}

func (i *inspectVersionScreen) startInspect() tea.Cmd {
	if i.afterSelect != nil {
		return i.afterSelect(i.plan)
	}
	return startInspectSelection(i.service, i.plan)
}

// selectedLatestModuleVersions returns the latest selected tag for each module prefix.
func (i *inspectVersionScreen) selectedLatestModuleVersions() []string {
	if i == nil {
		return nil
	}
	versions := make([]string, 0, len(i.info.ModuleLatestOptions))
	for _, option := range i.info.ModuleLatestOptions {
		version := strings.TrimSpace(option.Version)
		if version == "" {
			continue
		}
		versions = append(versions, version)
	}
	return versions
}

// pluralizeCommits returns the optional plural suffix for one commit count.
func pluralizeCommits(count int) string {
	if count == 1 {
		return ""
	}
	return "s"
}

// shouldOfferLatestTagOption reports whether the legacy latest-tag row adds value beyond current package/release rows.
func shouldOfferLatestTagOption(latestSemver string, latestRelease string, currentPackageVersion string) bool {
	latestSemver = strings.TrimSpace(latestSemver)
	if latestSemver == "" {
		return false
	}
	return latestSemver != strings.TrimSpace(latestRelease) && latestSemver != strings.TrimSpace(currentPackageVersion)
}

// resetForm rebuilds the current version form to clear completion state.
func (i *inspectVersionScreen) resetForm() tea.Cmd {
	i.buildForm()
	if i.form == nil {
		return nil
	}
	return i.form.Init()
}

// HandleBack consumes Esc to move to the previous picker step.
func (i *inspectVersionScreen) HandleBack() (tea.Cmd, bool) {
	if i == nil {
		return nil, false
	}
	if i.popPreviousStep() {
		i.buildForm()
		if i.form == nil {
			return nil, true
		}
		return i.form.Init(), true
	}
	switch i.step {
	case inspectVersionBranch, inspectVersionSelect:
		return popScreenCmd(), true
	case inspectVersionCommit, inspectVersionVersion, inspectVersionCustomRef, inspectVersionConfirm:
		// Without forward-step history we cannot infer an exact reverse step,
		// so return to the prior screen instead of guessing.
		return popScreenCmd(), true
	default:
		return nil, false
	}
}
