// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"errors"
	"fmt"
	"sort"
	"strings"

	"github.com/charmbracelet/bubbles/list"
	tea "github.com/charmbracelet/bubbletea"
)

// repoDeletePhase tracks which full-screen step is active in the artifact delete flow.
type repoDeletePhase int

const (
	// repoDeletePhaseRepoPicker shows the artifact picker list.
	repoDeletePhaseRepoPicker repoDeletePhase = iota
	// repoDeletePhaseScopePicker shows the artifact-vs-branch delete choice.
	repoDeletePhaseScopePicker
	// repoDeletePhaseBranchPicker shows branch lineages for branch-only deletion.
	repoDeletePhaseBranchPicker
	// repoDeletePhaseConfirm shows the final destructive confirmation summary.
	repoDeletePhaseConfirm
)

const (
	// repoDeleteEmptyChoice is the placeholder row when no repos are available.
	repoDeleteEmptyChoice = "__repo_delete_empty__"
	// repoDeleteLegacyBranchChoice encodes the legacy unscoped branch row value.
	repoDeleteLegacyBranchChoice = "__repo_delete_legacy_branch__"
)

const (
	// repoDeleteScopeBranch selects branch-only deletion.
	repoDeleteScopeBranch = "branch"
	// repoDeleteScopeRepo selects whole-artifact deletion.
	repoDeleteScopeRepo = "repo"
)

// repoDeleteConfirmAction captures the selected confirmation action.
type repoDeleteConfirmAction int

const (
	// repoDeleteConfirmCancel returns to the previous picker without deleting data.
	repoDeleteConfirmCancel repoDeleteConfirmAction = iota
	// repoDeleteConfirmDelete permanently removes the selected branch lineage or artifact.
	repoDeleteConfirmDelete
)

// repoDeleteListRow stores one rendered picker row and its selectability.
type repoDeleteListRow struct {
	value      string
	label      string
	selectable bool
}

// repoDeleteListItem is one list item backing the delete-flow list model.
type repoDeleteListItem struct {
	value      string
	label      string
	selectable bool
}

// FilterValue returns the search corpus used by list filtering.
func (item repoDeleteListItem) FilterValue() string {
	return strings.TrimSpace(item.label + " " + item.value)
}

// Title returns the rendered list label.
func (item repoDeleteListItem) Title() string {
	return item.label
}

// Description returns the optional second line for the row.
func (item repoDeleteListItem) Description() string {
	return ""
}

// repoDeleteScreen renders the TUI-only artifact/branch deletion flow.
type repoDeleteScreen struct {
	service        Service
	width          int
	height         int
	phase          repoDeletePhase
	repoOptions    []RepoDeleteOption
	rows           []repoDeleteListRow
	list           list.Model
	choice         string
	selectedRepo   RepoDeleteOption
	preview        RepoDeletePreview
	selectedMode   string
	selectedBranch RepoDeleteBranch
	loadErr        error
	action         repoDeleteConfirmAction
}

// newRepoDeleteScreen constructs the artifact delete flow screen.
func newRepoDeleteScreen(service Service) screen {
	s := &repoDeleteScreen{service: service, phase: repoDeletePhaseRepoPicker}
	s.loadRepoOptions()
	s.rebuildList()
	return s
}

// ID returns the stable screen identifier.
func (r *repoDeleteScreen) ID() screenID { return screenRepoDelete }

// Init returns the initial Bubble Tea command for the delete flow.
func (r *repoDeleteScreen) Init() tea.Cmd { return nil }

// SetSize applies the framed content size to the active view.
func (r *repoDeleteScreen) SetSize(width, height int) {
	r.width = width
	r.height = height
	r.applyListSize()
}

// Help returns the contextual help line for the active phase.
func (r *repoDeleteScreen) Help() string {
	return renderHelpLine(r.width, keyUpDownMove, keyEnterSelect, keyEscBack, keyCtrlCQuit)
}

// Update processes picker navigation and confirmation input.
func (r *repoDeleteScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	if r == nil {
		return r, nil
	}
	switch msg := msg.(type) {
	case tea.WindowSizeMsg:
		r.SetSize(msg.Width, msg.Height)
		return r, nil
	case tea.KeyMsg:
		if r.phase == repoDeletePhaseConfirm {
			return r.updateConfirm(msg)
		}
		return r.updateListPhase(msg)
	default:
		if r.phase == repoDeletePhaseConfirm {
			return r, nil
		}
		updatedList, cmd := r.list.Update(msg)
		r.list = updatedList
		r.choice = strings.TrimSpace(r.selectedChoice())
		return r, cmd
	}
}

// View renders the full-screen picker or confirmation step.
func (r *repoDeleteScreen) View() string {
	if r == nil {
		return ""
	}
	switch r.phase {
	case repoDeletePhaseScopePicker:
		return r.scopePickerView()
	case repoDeletePhaseBranchPicker:
		return r.branchPickerView()
	case repoDeletePhaseConfirm:
		return r.confirmView()
	default:
		return r.repoPickerView()
	}
}

// HandleBack consumes Esc for delete-flow subphases and filter clearing.
func (r *repoDeleteScreen) HandleBack() (tea.Cmd, bool) {
	if r == nil {
		return nil, false
	}
	if r.phase != repoDeletePhaseConfirm {
		if r.list.SettingFilter() || (r.list.FilterState() == list.FilterApplied && strings.TrimSpace(r.list.FilterValue()) != "") {
			updatedList, cmd := r.list.Update(tea.KeyMsg{Type: tea.KeyEsc})
			r.list = updatedList
			r.choice = strings.TrimSpace(r.selectedChoice())
			return cmd, true
		}
	}
	switch r.phase {
	case repoDeletePhaseConfirm:
		r.action = repoDeleteConfirmCancel
		if r.selectedMode == repoDeleteScopeBranch {
			r.phase = repoDeletePhaseBranchPicker
		} else {
			r.phase = repoDeletePhaseScopePicker
		}
		r.rebuildList()
		return nil, true
	case repoDeletePhaseBranchPicker:
		r.phase = repoDeletePhaseScopePicker
		r.rebuildList()
		return nil, true
	case repoDeletePhaseScopePicker:
		r.phase = repoDeletePhaseRepoPicker
		r.rebuildList()
		return nil, true
	default:
		return nil, false
	}
}

// loadRepoOptions refreshes artifact picker options from the service.
func (r *repoDeleteScreen) loadRepoOptions() {
	if r == nil || r.service == nil {
		r.repoOptions = nil
		return
	}
	options, err := r.service.RepoDeleteOptions(context.Background())
	if err != nil {
		r.repoOptions = nil
		r.loadErr = err
		return
	}
	r.loadErr = nil
	r.repoOptions = options
}

// updateListPhase handles Enter and generic list updates for list-backed phases.
func (r *repoDeleteScreen) updateListPhase(msg tea.KeyMsg) (screen, tea.Cmd) {
	if r == nil {
		return r, nil
	}
	if msg.String() == "enter" && !r.list.SettingFilter() {
		r.choice = strings.TrimSpace(r.selectedChoice())
		if !r.selectedRowSelectable() {
			return r, r.disabledChoiceModal()
		}
		return r, r.handleListSubmit()
	}
	updatedList, cmd := r.list.Update(msg)
	r.list = updatedList
	r.choice = strings.TrimSpace(r.selectedChoice())
	return r, cmd
}

// updateConfirm handles the final destructive confirmation step.
func (r *repoDeleteScreen) updateConfirm(msg tea.KeyMsg) (screen, tea.Cmd) {
	if r == nil {
		return r, nil
	}
	switch msg.String() {
	case "up", "k":
		r.action = repoDeleteConfirmCancel
		return r, nil
	case "down", "j":
		r.action = repoDeleteConfirmDelete
		return r, nil
	case "enter":
		if r.action == repoDeleteConfirmDelete {
			return r, r.startDelete()
		}
		if cmd, handled := r.HandleBack(); handled {
			return r, cmd
		}
		return r, nil
	default:
		return r, nil
	}
}

// handleListSubmit routes the active list selection to the next phase.
func (r *repoDeleteScreen) handleListSubmit() tea.Cmd {
	if r == nil {
		return nil
	}
	if !r.selectedRowSelectable() {
		return r.disabledChoiceModal()
	}
	switch r.phase {
	case repoDeletePhaseScopePicker:
		return r.handleScopeSubmit()
	case repoDeletePhaseBranchPicker:
		return r.handleBranchSubmit()
	default:
		return r.handleRepoSubmit()
	}
}

// handleRepoSubmit stores the selected artifact and advances to scope selection.
func (r *repoDeleteScreen) handleRepoSubmit() tea.Cmd {
	choice := strings.TrimSpace(r.choice)
	if choice == "" || choice == repoDeleteEmptyChoice {
		return openModalCmd(newErrorModal(
			"Pick an artifact",
			[]string{"Choose one artifact to remove, or press esc to go back."},
			"repo-delete-empty",
		))
	}
	for _, option := range r.repoOptions {
		if strings.TrimSpace(option.ArtifactID) != choice {
			continue
		}
		r.selectedRepo = option
		r.selectedMode = ""
		r.selectedBranch = RepoDeleteBranch{}
		preview, err := r.service.RepoDeletePreview(context.Background(), choice)
		if err != nil {
			return openModalCmd(newErrorModal("Unable to load artifact details", []string{err.Error()}, "repo-delete-preview-error"))
		}
		r.preview = preview
		r.phase = repoDeletePhaseScopePicker
		r.action = repoDeleteConfirmCancel
		r.rebuildList()
		return nil
	}
	return openModalCmd(newErrorModal("Pick an artifact", []string{"Choose one artifact to remove, or press esc to go back."}, "repo-delete-empty"))
}

// handleScopeSubmit advances from scope selection into branch selection or final confirmation.
func (r *repoDeleteScreen) handleScopeSubmit() tea.Cmd {
	choice := strings.TrimSpace(r.choice)
	switch choice {
	case repoDeleteScopeBranch:
		if !r.hasNamedBranchChoices() {
			return r.disabledChoiceModal()
		}
		r.selectedMode = repoDeleteScopeBranch
		r.phase = repoDeletePhaseBranchPicker
		r.action = repoDeleteConfirmCancel
		r.rebuildList()
		return nil
	case repoDeleteScopeRepo:
		r.selectedMode = repoDeleteScopeRepo
		r.selectedBranch = RepoDeleteBranch{}
		r.phase = repoDeletePhaseConfirm
		r.action = repoDeleteConfirmCancel
		return nil
	default:
		return openModalCmd(newErrorModal("Choose an action", []string{"Pick whether to delete one branch lineage or the entire artifact."}, "repo-delete-scope-empty"))
	}
}

// handleBranchSubmit stores the selected branch lineage and advances to final confirmation.
func (r *repoDeleteScreen) handleBranchSubmit() tea.Cmd {
	choice := strings.TrimSpace(r.choice)
	if choice == "" || choice == repoDeleteEmptyChoice {
		return openModalCmd(newErrorModal("Pick a branch", []string{"Choose one branch lineage to remove, or press esc to go back."}, "repo-delete-branch-empty"))
	}
	branchName := repoDeleteBranchNameFromChoice(choice)
	for _, branch := range r.preview.Branches {
		if strings.TrimSpace(branch.Name) != branchName {
			continue
		}
		r.selectedMode = repoDeleteScopeBranch
		r.selectedBranch = branch
		r.phase = repoDeletePhaseConfirm
		r.action = repoDeleteConfirmCancel
		return nil
	}
	return openModalCmd(newErrorModal("Pick a branch", []string{"Choose one branch lineage to remove, or press esc to go back."}, "repo-delete-branch-empty"))
}

// startDelete launches one work screen that removes the selected target.
func (r *repoDeleteScreen) startDelete() tea.Cmd {
	if r == nil {
		return nil
	}
	repoID := strings.TrimSpace(r.selectedRepo.ArtifactID)
	title := "Removing artifact"
	message := fmt.Sprintf("Deleting all ingested data for %s...", repoID)
	successTitle := "Artifact removed"
	successBody := []string{
		fmt.Sprintf("Removed all ingested data for %s.", repoID),
		"Post-delete audit found no remaining artifact-owned nodes.",
	}
	work := func() (tea.Cmd, error) {
		if err := r.service.DeleteRepo(context.Background(), repoID); err != nil {
			var auditErr *RepoDeleteAuditError
			if errors.As(err, &auditErr) {
				return tea.Sequence(
					popScreenCmd(),
					replaceScreenCmd(newRepoDeleteScreen(r.service)),
					openModalCmd(newErrorModal("Delete incomplete", auditErr.Report.SummaryLines(), "repo-delete-audit-error")),
				), nil
			}
			return nil, err
		}
		return tea.Sequence(
			popScreenCmd(),
			replaceScreenCmd(newRepoDeleteScreen(r.service)),
			openModalCmd(newErrorModal(successTitle, successBody, "repo-delete-done")),
		), nil
	}
	if r.selectedMode == repoDeleteScopeBranch {
		title = "Removing branch"
		message = fmt.Sprintf("Deleting branch lineage %s from %s...", repoDeleteBranchDisplay(r.selectedBranch.Name), repoID)
		successTitle = "Branch removed"
		successBody = []string{
			fmt.Sprintf("Removed branch lineage %s from %s.", repoDeleteBranchDisplay(r.selectedBranch.Name), repoID),
			"Post-delete audit found no remaining artifact-owned nodes for that branch lineage.",
		}
		branchName := strings.TrimSpace(r.selectedBranch.Name)
		work = func() (tea.Cmd, error) {
			if err := r.service.DeleteRepoBranch(context.Background(), repoID, branchName); err != nil {
				var auditErr *RepoDeleteAuditError
				if errors.As(err, &auditErr) {
					return tea.Sequence(
						popScreenCmd(),
						replaceScreenCmd(newRepoDeleteScreen(r.service)),
						openModalCmd(newErrorModal("Delete incomplete", auditErr.Report.SummaryLines(), "repo-delete-branch-audit-error")),
					), nil
				}
				return nil, err
			}
			return tea.Sequence(
				popScreenCmd(),
				replaceScreenCmd(newRepoDeleteScreen(r.service)),
				openModalCmd(newErrorModal(successTitle, successBody, "repo-delete-branch-done")),
			), nil
		}
	}
	return pushScreenCmd(newWorkScreen(title, message, work))
}

// rebuildList rebuilds the current full-screen list for the active phase.
func (r *repoDeleteScreen) rebuildList() {
	if r == nil {
		return
	}
	switch r.phase {
	case repoDeletePhaseScopePicker:
		r.rows = buildRepoDeleteScopeRows(r.preview)
		r.buildList(false, false, r.preferredChoiceForPhase())
	case repoDeletePhaseBranchPicker:
		r.rows = buildRepoDeleteBranchRows(r.preview.Branches)
		r.buildList(true, true, r.preferredChoiceForPhase())
	case repoDeletePhaseConfirm:
		r.rows = nil
	default:
		r.rows = buildRepoDeleteRepoRows(r.repoOptions)
		r.buildList(true, true, r.preferredChoiceForPhase())
	}
}

// buildList constructs one list model for the active picker phase.
func (r *repoDeleteScreen) buildList(filterEnabled bool, filterPrompt bool, preferredChoice string) {
	if r == nil {
		return
	}
	delegate := list.NewDefaultDelegate()
	delegate.ShowDescription = false
	delegate.SetSpacing(0)
	delegate.Styles.NormalTitle = plainOptionStyle().PaddingLeft(2)
	delegate.Styles.SelectedTitle = selectedOptionStyle().PaddingLeft(1)
	delegate.Styles.DimmedTitle = bulletStyle().PaddingLeft(2)
	r.list = list.New(repoDeleteListItems(r.rows), delegate, 0, 0)
	r.list.SetShowTitle(false)
	r.list.SetShowStatusBar(false)
	r.list.SetShowHelp(false)
	r.list.SetShowPagination(false)
	r.list.SetShowFilter(filterEnabled)
	r.list.SetFilteringEnabled(filterEnabled)
	r.list.DisableQuitKeybindings()
	r.list.Styles.NoItems = bulletStyle()
	if filterEnabled {
		r.list.FilterInput.Prompt = "Filter (fzf-style): "
		if filterPrompt {
			r.list.FilterInput.Placeholder = "Press / to fuzzy-find rows"
		}
		r.list.FilterInput.CharLimit = 512
		r.list.Filter = knownRepoPickerFilterRanks
		r.list.SetFilterState(list.Unfiltered)
	}
	if choice := preferredChoice; choice != "" && r.selectChoice(choice) {
		r.choice = choice
	} else if choice := firstSelectableRepoDeleteChoice(r.rows); choice != "" {
		if index := repoDeleteChoiceIndex(r.rows, choice); index >= 0 {
			r.list.Select(index)
			r.choice = choice
		}
	} else {
		r.choice = ""
	}
	r.applyListSize()
}

// applyListSize constrains the list viewport to the framed content area.
func (r *repoDeleteScreen) applyListSize() {
	if r == nil || r.phase == repoDeletePhaseConfirm || r.width <= 0 || r.height <= 0 {
		return
	}
	r.list.SetSize(screenFrameContentWidth(r.width), knownRepoPickerListHeight(r.height))
}

// repoPickerView renders the full-screen artifact picker.
func (r *repoDeleteScreen) repoPickerView() string {
	lines := []string{
		titleStyle().Render("Remove ingested data"),
		introStyle().Render("Choose one artifact to manage deletion."),
		bulletStyle().Render("This flow will make you choose between branch-only deletion and deleting the entire artifact."),
		"",
	}
	if r.loadErr != nil {
		lines = append(lines, bulletStyle().Render("Unable to load artifact list: "+r.loadErr.Error()), "")
	}
	lines = append(lines, r.list.View())
	return screenFrameStyle().Render(strings.TrimRight(strings.Join(lines, "\n"), "\n"))
}

// scopePickerView renders the artifact-vs-branch deletion choice.
func (r *repoDeleteScreen) scopePickerView() string {
	artifactLabel := strings.TrimSpace(r.selectedRepo.Display)
	if artifactLabel == "" {
		artifactLabel = strings.TrimSpace(r.selectedRepo.ArtifactID)
	}
	lines := []string{
		titleStyle().Render("Choose delete scope"),
		introStyle().Render(artifactLabel),
		bulletStyle().Render("Delete one branch lineage if you only need to remove one lineage. Delete the entire artifact only when you are sure every lineage should be removed."),
		"",
		r.list.View(),
	}
	return screenFrameStyle().Render(strings.TrimRight(strings.Join(lines, "\n"), "\n"))
}

// branchPickerView renders the branch lineage picker for branch-only deletion.
func (r *repoDeleteScreen) branchPickerView() string {
	repoLabel := strings.TrimSpace(r.selectedRepo.Display)
	if repoLabel == "" {
		repoLabel = strings.TrimSpace(r.selectedRepo.ArtifactID)
	}
	lines := []string{
		titleStyle().Render("Choose branch lineage"),
		introStyle().Render(repoLabel),
		bulletStyle().Render("Pick exactly one branch lineage to remove. This will keep the rest of the artifact intact."),
		"",
		r.list.View(),
	}
	return screenFrameStyle().Render(strings.TrimRight(strings.Join(lines, "\n"), "\n"))
}

// confirmView renders the final destructive confirmation step.
func (r *repoDeleteScreen) confirmView() string {
	lines := []string{
		titleStyle().Render("Confirm deletion"),
		introStyle().Render(strings.TrimSpace(r.selectedRepo.ArtifactID)),
		"",
	}
	if r.selectedMode == repoDeleteScopeBranch {
		lines = append(
			lines,
			introStyle().Render("This will permanently remove one branch lineage for this artifact."),
			bulletStyle().Render("Other branches and artifact index data will remain when possible."),
			bulletStyle().Render("Selected branch lineage: "+repoDeleteBranchDisplay(r.selectedBranch.Name)),
		)
		if r.selectedBranch.CurrentSnapshot > 0 {
			lines = append(lines, bulletStyle().Render(fmt.Sprintf("Current snapshot: %d", r.selectedBranch.CurrentSnapshot)))
		}
		if commit := strings.TrimSpace(r.selectedBranch.LastProcessedCommit); commit != "" {
			lines = append(lines, bulletStyle().Render("Last processed commit: "+commit))
		}
	} else {
		lines = append(
			lines,
			introStyle().Render("This will permanently remove all ingested data for every branch lineage of this artifact."),
			bulletStyle().Render("Deleted data includes code.Project, code.Package, code.Block, artifact.Metadata, ingest.Task, and the artifact.Index entry."),
		)
		if r.preview.DefaultBranch != "" {
			lines = append(lines, bulletStyle().Render("Default branch in index: "+r.preview.DefaultBranch))
		}
		if r.preview.LegacyUnscopedCount > 0 {
			lines = append(lines, bulletStyle().Render(fmt.Sprintf("Legacy unscoped lineages also removed: %d", r.preview.LegacyUnscopedCount)))
		}
		lines = append(lines, "", introStyle().Render("Branch lineages to remove:"))
		lines = append(lines, r.confirmBranchLines(r.preview.Branches)...)
	}
	lines = append(
		lines,
		"",
		introStyle().Render("Action:"),
		r.confirmActionLine(repoDeleteConfirmCancel, "Keep data and go back"),
		r.confirmActionLine(repoDeleteConfirmDelete, "Delete permanently"),
		"",
		hintStyle().Render("Use up/down to choose an action. Press enter to continue or esc to go back."),
	)
	return screenFrameStyle().Render(strings.TrimRight(strings.Join(lines, "\n"), "\n"))
}

// confirmBranchLines renders one height-aware branch summary list for confirmation.
func (r *repoDeleteScreen) confirmBranchLines(branches []RepoDeleteBranch) []string {
	if len(branches) == 0 {
		return []string{bulletStyle().Render("• No branch rows found")}
	}
	copyBranches := append([]RepoDeleteBranch(nil), branches...)
	sort.Slice(copyBranches, func(left int, right int) bool {
		leftDefault := strings.TrimSpace(copyBranches[left].Name) == strings.TrimSpace(r.preview.DefaultBranch) && r.preview.DefaultBranch != ""
		rightDefault := strings.TrimSpace(copyBranches[right].Name) == strings.TrimSpace(r.preview.DefaultBranch) && r.preview.DefaultBranch != ""
		if leftDefault != rightDefault {
			return leftDefault
		}
		leftLegacy := copyBranches[left].LegacyUnscoped
		rightLegacy := copyBranches[right].LegacyUnscoped
		if leftLegacy != rightLegacy {
			return !leftLegacy
		}
		return strings.ToLower(strings.TrimSpace(copyBranches[left].Display)) < strings.ToLower(strings.TrimSpace(copyBranches[right].Display))
	})
	lines := make([]string, 0, len(copyBranches))
	for _, branch := range copyBranches {
		summary := repoDeleteBranchDisplay(branch.Name)
		if branch.CurrentSnapshot > 0 {
			summary = fmt.Sprintf("%s  snapshot=%d", summary, branch.CurrentSnapshot)
		}
		if commit := strings.TrimSpace(branch.LastProcessedCommit); commit != "" {
			summary = fmt.Sprintf("%s  commit=%s", summary, commit)
		}
		lines = append(lines, bulletStyle().Render("• "+summary))
	}
	return lines
}

// confirmActionLine renders one selectable confirmation action row.
func (r *repoDeleteScreen) confirmActionLine(action repoDeleteConfirmAction, label string) string {
	style := plainOptionStyle().PaddingLeft(2)
	prefix := "  "
	if r != nil && r.action == action {
		style = selectedOptionStyle().PaddingLeft(1)
		prefix = "> "
	}
	return style.Render(prefix + label)
}

// selectedChoice returns the currently highlighted row value.
func (r *repoDeleteScreen) selectedChoice() string {
	if r == nil {
		return ""
	}
	selected := r.list.SelectedItem()
	item, ok := selected.(repoDeleteListItem)
	if !ok {
		return ""
	}
	return strings.TrimSpace(item.value)
}

// buildRepoDeleteRepoRows shapes artifact rows for the first picker.
func buildRepoDeleteRepoRows(options []RepoDeleteOption) []repoDeleteListRow {
	rows := make([]repoDeleteListRow, 0, len(options))
	for _, option := range options {
		repoID := strings.TrimSpace(option.ArtifactID)
		if repoID == "" {
			continue
		}
		label := strings.TrimSpace(option.Display)
		if label == "" {
			label = repoID
		}
		details := make([]string, 0, 2)
		if option.BranchCount > 0 {
			countLabel := fmt.Sprintf("%d lineage", option.BranchCount)
			if option.BranchCount != 1 {
				countLabel += "s"
			}
			details = append(details, countLabel)
		}
		if branch := strings.TrimSpace(option.DefaultBranch); branch != "" {
			details = append(details, fmt.Sprintf("default %s", branch))
		}
		if len(details) > 0 {
			label = fmt.Sprintf("%s [%s]", label, strings.Join(details, " | "))
		}
		rows = append(rows, repoDeleteListRow{value: repoID, label: label, selectable: true})
	}
	sort.Slice(rows, func(left int, right int) bool {
		leftLabel := strings.ToLower(strings.TrimSpace(rows[left].label))
		rightLabel := strings.ToLower(strings.TrimSpace(rows[right].label))
		if leftLabel == rightLabel {
			return strings.ToLower(strings.TrimSpace(rows[left].value)) < strings.ToLower(strings.TrimSpace(rows[right].value))
		}
		return leftLabel < rightLabel
	})
	if len(rows) == 0 {
		return []repoDeleteListRow{{value: repoDeleteEmptyChoice, label: "No ingested artifacts found", selectable: false}}
	}
	return rows
}

// buildRepoDeleteScopeRows shapes the explicit artifact-vs-branch delete options.
func buildRepoDeleteScopeRows(preview RepoDeletePreview) []repoDeleteListRow {
	namedBranches := 0
	for _, branch := range preview.Branches {
		if repoDeleteBranchIsLegacy(branch) {
			continue
		}
		namedBranches++
	}
	branchLabel := "Delete one branch lineage"
	if namedBranches == 1 {
		for _, branch := range preview.Branches {
			if repoDeleteBranchIsLegacy(branch) {
				continue
			}
			branchLabel = fmt.Sprintf("Delete one branch lineage [%s]", repoDeleteBranchDisplay(branch.Name))
			break
		}
	}
	if namedBranches == 0 {
		branchLabel = "Delete one branch lineage [unavailable: only legacy unscoped data exists]"
	}
	return []repoDeleteListRow{
		{value: repoDeleteScopeBranch, label: branchLabel, selectable: namedBranches > 0},
		{value: repoDeleteScopeRepo, label: "Delete the entire artifact and every branch lineage", selectable: true},
	}
}

// buildRepoDeleteBranchRows shapes the branch lineage picker rows.
func buildRepoDeleteBranchRows(branches []RepoDeleteBranch) []repoDeleteListRow {
	rows := make([]repoDeleteListRow, 0, len(branches))
	for _, branch := range branches {
		if repoDeleteBranchIsLegacy(branch) {
			continue
		}
		value := repoDeleteBranchChoiceValue(branch.Name)
		label := strings.TrimSpace(branch.Display)
		if label == "" {
			label = repoDeleteBranchDisplay(branch.Name)
		}
		if branch.CurrentSnapshot > 0 {
			label = fmt.Sprintf("%s  snapshot=%d", label, branch.CurrentSnapshot)
		}
		if commit := strings.TrimSpace(branch.LastProcessedCommit); commit != "" {
			label = fmt.Sprintf("%s  commit=%s", label, commit)
		}
		rows = append(rows, repoDeleteListRow{value: value, label: label, selectable: true})
	}
	sort.Slice(rows, func(left int, right int) bool {
		return strings.ToLower(strings.TrimSpace(rows[left].label)) < strings.ToLower(strings.TrimSpace(rows[right].label))
	})
	if len(rows) == 0 {
		return []repoDeleteListRow{{value: repoDeleteEmptyChoice, label: "No branch lineages found", selectable: false}}
	}
	return rows
}

// repoDeleteListItems maps rows into list items.
func repoDeleteListItems(rows []repoDeleteListRow) []list.Item {
	items := make([]list.Item, 0, len(rows))
	for _, row := range rows {
		items = append(items, repoDeleteListItem{value: strings.TrimSpace(row.value), label: strings.TrimSpace(row.label), selectable: row.selectable})
	}
	return items
}

// repoDeleteChoiceIndex reports one row index for a value.
func repoDeleteChoiceIndex(rows []repoDeleteListRow, value string) int {
	value = strings.TrimSpace(value)
	for index, row := range rows {
		if strings.TrimSpace(row.value) == value {
			return index
		}
	}
	return -1
}

// firstSelectableRepoDeleteChoice returns the first selectable picker value.
func firstSelectableRepoDeleteChoice(rows []repoDeleteListRow) string {
	for _, row := range rows {
		value := strings.TrimSpace(row.value)
		if !row.selectable || value == "" || value == repoDeleteEmptyChoice {
			continue
		}
		return value
	}
	return ""
}

// repoDeleteBranchChoiceValue encodes one branch name into a stable list value.
func repoDeleteBranchChoiceValue(branch string) string {
	if strings.TrimSpace(branch) == "" {
		return repoDeleteLegacyBranchChoice
	}
	return strings.TrimSpace(branch)
}

// repoDeleteBranchNameFromChoice decodes one list value back into the stored branch name.
func repoDeleteBranchNameFromChoice(choice string) string {
	choice = strings.TrimSpace(choice)
	if choice == repoDeleteLegacyBranchChoice {
		return ""
	}
	return choice
}

// repoDeleteBranchDisplay renders one branch label for the TUI delete flow.
func repoDeleteBranchDisplay(branch string) string {
	branch = strings.TrimSpace(branch)
	if branch == "" {
		return "(legacy unscoped artifact_ref)"
	}
	return branch
}

// preferredChoiceForPhase returns the previously selected value for the active picker phase.
func (r *repoDeleteScreen) preferredChoiceForPhase() string {
	if r == nil {
		return ""
	}
	switch r.phase {
	case repoDeletePhaseScopePicker:
		return strings.TrimSpace(r.selectedMode)
	case repoDeletePhaseBranchPicker:
		return repoDeleteBranchChoiceValue(r.selectedBranch.Name)
	case repoDeletePhaseRepoPicker:
		return strings.TrimSpace(r.selectedRepo.ArtifactID)
	default:
		return ""
	}
}

// selectChoice restores one row selection when it still exists in the rebuilt list.
func (r *repoDeleteScreen) selectChoice(choice string) bool {
	if r == nil {
		return false
	}
	index := repoDeleteChoiceIndex(r.rows, choice)
	if index < 0 {
		return false
	}
	r.list.Select(index)
	return true
}

// selectedRowSelectable reports whether the highlighted row is currently actionable.
func (r *repoDeleteScreen) selectedRowSelectable() bool {
	if r == nil {
		return false
	}
	choice := strings.TrimSpace(r.choice)
	for _, row := range r.rows {
		if strings.TrimSpace(row.value) == choice {
			return row.selectable
		}
	}
	return false
}

// disabledChoiceModal explains why the current row cannot be entered.
func (r *repoDeleteScreen) disabledChoiceModal() tea.Cmd {
	if r == nil {
		return nil
	}
	title := "Choose an action"
	body := []string{"Pick one actionable row to continue, or press esc to go back."}
	if r.phase == repoDeletePhaseBranchPicker {
		title = "Pick a branch"
		body = []string{"Choose one branch lineage to remove, or press esc to go back."}
	}
	return openModalCmd(newErrorModal(title, body, "repo-delete-disabled-choice"))
}

// hasNamedBranchChoices reports whether the preview includes at least one named branch lineage.
func (r *repoDeleteScreen) hasNamedBranchChoices() bool {
	if r == nil {
		return false
	}
	for _, branch := range r.preview.Branches {
		if repoDeleteBranchIsLegacy(branch) {
			continue
		}
		return true
	}
	return false
}

// repoDeleteBranchIsLegacy normalizes legacy-unscoped detection for delete-flow branch rows.
func repoDeleteBranchIsLegacy(branch RepoDeleteBranch) bool {
	return branch.LegacyUnscoped || strings.TrimSpace(branch.Name) == ""
}
