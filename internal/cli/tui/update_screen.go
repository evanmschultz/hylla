// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"sort"
	"strings"

	"github.com/charmbracelet/bubbles/list"
	tea "github.com/charmbracelet/bubbletea"
)

// updatePhase tracks which step of the update-management flow is active.
type updatePhase int

const (
	// updatePhasePicker shows the batch-selection list.
	updatePhasePicker updatePhase = iota
	// updatePhaseConfirm shows the final confirmation summary.
	updatePhaseConfirm
)

const (
	// updateEmptyChoice is the placeholder value used when no update rows exist.
	updateEmptyChoice = "__update_empty__"
	// updateShortHashLength keeps commit displays compact in picker and confirmation summaries.
	updateShortHashLength = 12
	// updatePolicyModalID identifies the in-screen update-policy selection modal.
	updatePolicyModalID = "update-policy"
	// updatePolicyChoiceStableRelease persists stable release/tag tracking for the selected lineage.
	updatePolicyChoiceStableRelease = "stable_release"
	// updatePolicyChoiceFloatingBranch persists branch-head tracking for the selected lineage.
	updatePolicyChoiceFloatingBranch = "floating_branch"
	// updatePolicyChoicePinned persists pinned/no-auto-advance behavior for the selected lineage.
	updatePolicyChoicePinned = "pinned"
	// updateSourceModalID identifies the in-screen local-vs-remote choice modal.
	updateSourceModalID = "update-source"
	// updateSourceChoiceLocalValue keeps the local-HEAD modal choice stable.
	updateSourceChoiceLocalValue = "local"
	// updateSourceChoiceRemoteValue keeps the tracked-remote modal choice stable.
	updateSourceChoiceRemoteValue = "remote"
)

// updateConfirmAction captures the selected confirmation action.
type updateConfirmAction int

const (
	// updateConfirmBack returns to the picker without submitting updates.
	updateConfirmBack updateConfirmAction = iota
	// updateConfirmRun launches the update work screen.
	updateConfirmRun
)

// updateOptionsLoadedMsg reports the async result of loading update picker rows.
type updateOptionsLoadedMsg struct {
	options []UpdateArtifactOption
	err     error
}

// updateListItem is one selectable row in the update-management picker.
type updateListItem struct {
	value      string
	label      string
	subtitle   string
	selectable bool
	selected   bool
}

// FilterValue returns the searchable corpus for the row.
func (item updateListItem) FilterValue() string {
	return strings.TrimSpace(item.label + " " + item.value + " " + item.subtitle)
}

// Title returns the rendered picker label.
func (item updateListItem) Title() string {
	prefix := "[ ]"
	if item.selected {
		prefix = "[x]"
	}
	if strings.TrimSpace(item.label) == "" {
		return prefix + " " + item.value
	}
	return prefix + " " + item.label
}

// Description returns the rendered picker subline.
func (item updateListItem) Description() string {
	return item.subtitle
}

// updateScreen renders the TUI-only ingested-source update flow.
type updateScreen struct {
	service       Service
	width         int
	height        int
	loading       bool
	phase         updatePhase
	options       []UpdateArtifactOption
	list          list.Model
	selected      map[string]struct{}
	choice        string
	policyRef     string
	loadErr       error
	action        updateConfirmAction
	sourceChoices map[string]string
}

// newUpdateScreen constructs the batch update flow screen.
func newUpdateScreen(service Service) screen {
	s := &updateScreen{
		service:       service,
		loading:       true,
		phase:         updatePhasePicker,
		selected:      map[string]struct{}{},
		sourceChoices: map[string]string{},
	}
	s.rebuildList(true)
	return s
}

// ID returns the stable screen identifier.
func (u *updateScreen) ID() screenID { return screenUpdate }

// Init returns the initial Bubble Tea command for the update flow.
func (u *updateScreen) Init() tea.Cmd {
	if u == nil || !u.loading {
		return nil
	}
	return loadUpdateOptionsCmd(u.service)
}

// SetSize applies the framed content size to the active view.
func (u *updateScreen) SetSize(width, height int) {
	u.width = width
	u.height = height
	u.applyListSize()
}

// Help returns the contextual help line for the active phase.
func (u *updateScreen) Help() string {
	if u == nil {
		return ""
	}
	if u.phase == updatePhaseConfirm {
		return renderHelpLine(u.width, keyUpDownMove, keyEnterSelect, keyEscBack, keyCtrlCQuit)
	}
	if u.loading {
		return renderHelpLine(u.width, keyEscBack, keyCtrlCQuit)
	}
	return renderHelpLine(u.width, keyUpDownMove, keySpaceToggle, keyCtrlASelectAll, keyUpdatePolicy, keyUpdateSource, keyEnterNext, keyEscBack, keyCtrlCQuit)
}

// Update processes picker navigation, selection toggles, and confirmation input.
func (u *updateScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	if u == nil {
		return u, nil
	}
	switch msg := msg.(type) {
	case tea.WindowSizeMsg:
		u.SetSize(msg.Width, msg.Height)
		return u, nil
	case updateOptionsLoadedMsg:
		u.loading = false
		if msg.err != nil {
			u.options = nil
			u.loadErr = msg.err
		} else {
			u.loadErr = nil
			u.options = append([]UpdateArtifactOption{}, msg.options...)
			updateOptionsStableSort(u.options)
		}
		u.rebuildList(true)
		return u, nil
	case modalResultMsg:
		return u.handleModalResult(msg)
	case tea.KeyMsg:
		if u.phase == updatePhaseConfirm {
			return u.updateConfirm(msg)
		}
		return u.updatePicker(msg)
	default:
		if u.phase == updatePhaseConfirm {
			return u, nil
		}
		updatedList, cmd := u.list.Update(msg)
		u.list = updatedList
		u.choice = strings.TrimSpace(u.selectedChoice())
		return u, cmd
	}
}

// View renders the full-screen picker or confirmation step.
func (u *updateScreen) View() string {
	if u == nil {
		return ""
	}
	if u.phase == updatePhaseConfirm {
		return u.confirmView()
	}
	return u.pickerView()
}

// HandleBack consumes Esc for picker filtering and confirmation back navigation.
func (u *updateScreen) HandleBack() (tea.Cmd, bool) {
	if u == nil {
		return nil, false
	}
	if u.phase != updatePhaseConfirm {
		if u.list.SettingFilter() || (u.list.FilterState() == list.FilterApplied && strings.TrimSpace(u.list.FilterValue()) != "") {
			updatedList, cmd := u.list.Update(tea.KeyMsg{Type: tea.KeyEsc})
			u.list = updatedList
			u.choice = strings.TrimSpace(u.selectedChoice())
			return cmd, true
		}
	}
	switch u.phase {
	case updatePhaseConfirm:
		u.action = updateConfirmBack
		u.phase = updatePhasePicker
		return nil, true
	default:
		return nil, false
	}
}

// updatePicker handles selection toggles and the first phase submit action.
func (u *updateScreen) updatePicker(msg tea.KeyMsg) (screen, tea.Cmd) {
	if u == nil {
		return u, nil
	}
	if u.loading {
		return u, nil
	}
	if strings.EqualFold(msg.String(), "p") && !u.list.SettingFilter() {
		return u, u.openPolicyChoiceModal()
	}
	if strings.EqualFold(msg.String(), "s") && !u.list.SettingFilter() {
		return u, u.openSourceChoiceModal()
	}
	if msg.Type == tea.KeyCtrlA && !u.list.SettingFilter() {
		return u, u.toggleAllSelectableChoices()
	}
	if msg.Type == tea.KeySpace && !u.list.SettingFilter() {
		return u, u.toggleSelectedChoice()
	}
	if msg.Type == tea.KeyEnter && !u.list.SettingFilter() {
		if u.selectedCount() == 0 {
			if cmd := u.ensureSelectedSourceChoice(); cmd != nil {
				return u, cmd
			}
			if !u.selectedRowSelectable() {
				return u, u.disabledChoiceModal()
			}
			choice := strings.TrimSpace(u.selectedChoice())
			if choice == "" || choice == updateEmptyChoice {
				return u, u.disabledChoiceModal()
			}
			if u.selected == nil {
				u.selected = map[string]struct{}{}
			}
			u.selected[choice] = struct{}{}
			u.choice = choice
		}
		if cmd := u.ensureSelectedSourceChoicesForBatch(); cmd != nil {
			return u, cmd
		}
		if u.selectedCount() == 0 {
			return u, u.disabledChoiceModal()
		}
		u.phase = updatePhaseConfirm
		u.action = updateConfirmRun
		return u, nil
	}
	updatedList, cmd := u.list.Update(msg)
	u.list = updatedList
	u.choice = strings.TrimSpace(u.selectedChoice())
	return u, cmd
}

// updateConfirm handles the final confirmation step.
func (u *updateScreen) updateConfirm(msg tea.KeyMsg) (screen, tea.Cmd) {
	if u == nil {
		return u, nil
	}
	switch msg.String() {
	case "up", "k":
		u.action = updateConfirmBack
		return u, nil
	case "down", "j":
		u.action = updateConfirmRun
		return u, nil
	case "enter":
		if u.action == updateConfirmRun {
			return u, u.startUpdate()
		}
		if cmd, handled := u.HandleBack(); handled {
			return u, cmd
		}
		return u, nil
	default:
		return u, nil
	}
}

// startUpdate launches one work screen that submits the selected target updates.
func (u *updateScreen) startUpdate() tea.Cmd {
	if u == nil {
		return nil
	}
	if u.service == nil {
		return openModalCmd(newErrorModal(
			"Unable to update",
			[]string{"The update service is unavailable."},
			"update-service-missing",
		))
	}
	targetIDs := u.selectedTargetIDs()
	if len(targetIDs) == 0 {
		return openModalCmd(newErrorModal(
			"Pick an update target",
			[]string{"Choose one or more repo/branch update targets before continuing."},
			"update-empty",
		))
	}
	return startUpdateSelection(u.service, UpdateArtifactsRequest{TargetIDs: targetIDs, SourceChoices: u.selectedSourceChoices()})
}

// startUpdateSelection starts one background update run and routes focus into its process logs.
func startUpdateSelection(service Service, req UpdateArtifactsRequest) tea.Cmd {
	if service == nil {
		return openModalCmd(newErrorModal(
			"Update failed",
			[]string{"tui service is unavailable"},
			"update-error",
		))
	}
	instance, err := service.StartUpdateArtifacts(context.Background(), req)
	if err != nil {
		return openModalCmd(newErrorModal(
			"Update failed",
			[]string{err.Error()},
			"update-error",
		))
	}
	if instance == nil {
		return openModalCmd(newErrorModal(
			"Update failed",
			[]string{"update did not start"},
			"update-error",
		))
	}
	return selectWorkspaceProcessCmd("ingest", instance.ID)
}

// rebuildList constructs the picker list for the active phase.
func (u *updateScreen) rebuildList(selectPreferred bool) {
	if u == nil {
		return
	}
	switch u.phase {
	case updatePhaseConfirm:
		u.list = list.Model{}
	default:
		u.buildList(true)
	}
	if selectPreferred {
		u.selectChoice(u.preferredChoice())
	}
}

// buildList constructs one list model for the update picker.
func (u *updateScreen) buildList(filterEnabled bool) {
	if u == nil {
		return
	}
	delegate := list.NewDefaultDelegate()
	delegate.ShowDescription = true
	delegate.SetSpacing(0)
	delegate.Styles.NormalTitle = plainOptionStyle().PaddingLeft(2)
	delegate.Styles.SelectedTitle = selectedOptionStyle().PaddingLeft(1)
	delegate.Styles.DimmedTitle = bulletStyle().PaddingLeft(2)
	u.list = list.New(updateListItems(u.options, u.selected), delegate, 0, 0)
	u.list.SetShowTitle(false)
	u.list.SetShowStatusBar(false)
	u.list.SetShowHelp(false)
	u.list.SetShowPagination(false)
	u.list.SetShowFilter(filterEnabled)
	u.list.SetFilteringEnabled(filterEnabled)
	u.list.DisableQuitKeybindings()
	u.list.Styles.NoItems = bulletStyle()
	if filterEnabled {
		u.list.FilterInput.Prompt = "Filter (fzf-style): "
		u.list.FilterInput.Placeholder = "Press / to fuzzy-find rows"
		u.list.FilterInput.CharLimit = 512
		u.list.Filter = knownRepoPickerFilterRanks
		u.list.SetFilterState(list.Unfiltered)
	}
	if choice := u.preferredChoice(); choice != "" && u.selectChoice(choice) {
		u.choice = choice
	} else if choice := firstSelectableUpdateChoice(u.options, u.selected); choice != "" {
		u.choice = choice
		u.selectChoice(choice)
	} else {
		u.choice = ""
	}
	u.applyListSize()
}

// applyListSize constrains the list viewport to the framed content area.
func (u *updateScreen) applyListSize() {
	if u == nil || u.phase == updatePhaseConfirm || u.width <= 0 || u.height <= 0 {
		return
	}
	u.list.SetSize(screenFrameContentWidth(u.width), knownRepoPickerListHeight(u.height))
}

// pickerView renders the full-screen update picker.
func (u *updateScreen) pickerView() string {
	lines := []string{
		titleStyle().Render("Update ingested data"),
		introStyle().Render("Select one or more repo/branch update targets."),
		"",
	}
	if u.loading {
		lines = append(
			lines,
			bulletStyle().Render("Loading grouped update plans..."),
			hintStyle().Render("The screen will populate as soon as planning finishes."),
			"",
		)
		return screenFrameStyle().Render(strings.TrimRight(strings.Join(lines, "\n"), "\n"))
	}
	lines = append(
		lines,
		bulletStyle().Render("Space toggles rows. Enter advances to a final confirmation step."),
		bulletStyle().Render("Press ctrl+a to toggle all actionable targets before confirming the batch update."),
		bulletStyle().Render("Press p to adopt or edit policy when the highlighted target has one clear lineage to change."),
		bulletStyle().Render("Press s to choose between a matching local checkout HEAD and the tracked remote target when Hylla requires an explicit source decision."),
		bulletStyle().Render("Unavailable rows either need policy adoption, contain blocked work, or do not currently have actionable updates."),
		"",
	)
	if u.loadErr != nil {
		lines = append(lines, bulletStyle().Render("Unable to load update rows: "+u.loadErr.Error()), "")
	} else if len(u.options) == 0 {
		lines = append(lines, bulletStyle().Render("No ingested update targets were found."), "")
	}
	lines = append(lines, u.list.View())
	return screenFrameStyle().Render(strings.TrimRight(strings.Join(lines, "\n"), "\n"))
}

// confirmView renders the final update confirmation step.
func (u *updateScreen) confirmView() string {
	lines := []string{
		titleStyle().Render("Confirm update"),
		introStyle().Render(fmt.Sprintf("%d selected target(s)", u.selectedCount())),
		bulletStyle().Render("This will update every actionable lineage within the selected repo/branch targets using their stored or safely inferred policy."),
		"",
	}
	selected := u.selectedOptions()
	if len(selected) == 0 {
		lines = append(lines, bulletStyle().Render("No selected targets were found."), "")
	} else {
		lines = append(lines, introStyle().Render("Selected targets:"))
		for _, option := range selected {
			lines = append(lines, bulletStyle().Render(renderUpdateOptionSummary(option)))
		}
		lines = append(lines, "")
	}
	lines = append(
		lines,
		introStyle().Render("Action:"),
		u.confirmActionLine(updateConfirmBack, "Go back"),
		u.confirmActionLine(updateConfirmRun, "Apply actionable lineage updates"),
		"",
		hintStyle().Render("Use up/down to choose an action. Press enter to continue or esc to go back."),
	)
	return screenFrameStyle().Render(strings.TrimRight(strings.Join(lines, "\n"), "\n"))
}

// confirmActionLine renders one selectable confirmation action row.
func (u *updateScreen) confirmActionLine(action updateConfirmAction, label string) string {
	style := plainOptionStyle().PaddingLeft(2)
	prefix := "  "
	if u != nil && u.action == action {
		style = selectedOptionStyle().PaddingLeft(1)
		prefix = "> "
	}
	return style.Render(prefix + label)
}

// toggleSelectedChoice flips the selection state for the highlighted row.
func (u *updateScreen) toggleSelectedChoice() tea.Cmd {
	if u == nil {
		return nil
	}
	choice := strings.TrimSpace(u.selectedChoice())
	if choice == "" || choice == updateEmptyChoice {
		return u.disabledChoiceModal()
	}
	option, ok := u.optionForChoice(choice)
	if !ok || (!option.Selectable && strings.TrimSpace(u.sourceChoices[strings.TrimSpace(option.TargetID)]) == "") {
		return u.disabledChoiceModal()
	}
	if u.selected == nil {
		u.selected = map[string]struct{}{}
	}
	if _, ok := u.selected[choice]; ok {
		delete(u.selected, choice)
	} else {
		u.selected[choice] = struct{}{}
	}
	u.choice = choice
	return u.refreshListItems()
}

// toggleAllSelectableChoices selects every actionable row, or clears them when they are already all selected.
func (u *updateScreen) toggleAllSelectableChoices() tea.Cmd {
	if u == nil {
		return nil
	}
	if u.filteredChoiceSelectionActive() && u.list.SelectedItem() == nil {
		if len(u.selected) == 0 {
			return u.disabledChoiceModal()
		}
		u.selected = map[string]struct{}{}
		return u.refreshListItems()
	}
	selectable := u.selectableChoices()
	if u.filteredChoiceSelectionActive() && len(selectable) == 0 {
		if len(u.selected) == 0 {
			return u.disabledChoiceModal()
		}
		u.selected = map[string]struct{}{}
		return u.refreshListItems()
	}
	if len(selectable) == 0 {
		return u.disabledChoiceModal()
	}
	if u.selected == nil {
		u.selected = map[string]struct{}{}
	}
	if u.filteredChoiceSelectionActive() {
		if selectedChoicesMatch(u.selected, selectable) {
			for _, choice := range selectable {
				delete(u.selected, choice)
			}
		} else {
			u.selected = map[string]struct{}{}
			for _, choice := range selectable {
				u.selected[choice] = struct{}{}
			}
		}
		if highlighted := strings.TrimSpace(u.selectedChoice()); highlighted != "" {
			u.choice = highlighted
		}
		return u.refreshListItems()
	}
	allSelected := true
	for _, choice := range selectable {
		if _, ok := u.selected[choice]; !ok {
			allSelected = false
			break
		}
	}
	if allSelected {
		for _, choice := range selectable {
			delete(u.selected, choice)
		}
	} else {
		for _, choice := range selectable {
			u.selected[choice] = struct{}{}
		}
	}
	if highlighted := strings.TrimSpace(u.selectedChoice()); highlighted != "" {
		u.choice = highlighted
	}
	return u.refreshListItems()
}

// filteredChoiceSelectionActive reports whether toggle-all should operate on the filtered visible set only.
func (u *updateScreen) filteredChoiceSelectionActive() bool {
	if u == nil {
		return false
	}
	return u.list.FilterState() == list.FilterApplied && strings.TrimSpace(u.list.FilterValue()) != ""
}

// refreshListItems updates the picker rows after selection changes.
func (u *updateScreen) refreshListItems() tea.Cmd {
	if u == nil {
		return nil
	}
	cmd := u.list.SetItems(updateListItems(u.options, u.selected))
	u.selectChoice(u.choice)
	if u.choice == "" {
		u.choice = strings.TrimSpace(u.selectedChoice())
	}
	return cmd
}

// selectedChoice returns the currently highlighted row value.
func (u *updateScreen) selectedChoice() string {
	if u == nil {
		return ""
	}
	item := u.list.SelectedItem()
	if item == nil {
		return u.choice
	}
	row, ok := item.(updateListItem)
	if !ok {
		return u.choice
	}
	return strings.TrimSpace(row.value)
}

// selectedRowSelectable reports whether the highlighted row is currently actionable.
func (u *updateScreen) selectedRowSelectable() bool {
	if u == nil {
		return false
	}
	option, ok := u.optionForChoice(u.selectedChoice())
	if !ok {
		return false
	}
	if option.Selectable {
		return true
	}
	return option.SourceChoiceRequired && strings.TrimSpace(u.sourceChoices[strings.TrimSpace(option.TargetID)]) != ""
}

// optionForChoice resolves one picker choice into the backing option.
func (u *updateScreen) optionForChoice(choice string) (UpdateArtifactOption, bool) {
	if u == nil {
		return UpdateArtifactOption{}, false
	}
	choice = strings.TrimSpace(choice)
	for _, option := range u.options {
		if strings.TrimSpace(option.TargetID) == choice {
			return option, true
		}
	}
	return UpdateArtifactOption{}, false
}

// preferredChoice returns the first selected item or the first selectable row.
func (u *updateScreen) preferredChoice() string {
	if u == nil {
		return ""
	}
	if choice := strings.TrimSpace(u.choice); choice != "" {
		return choice
	}
	if choice := firstSelectableUpdateChoice(u.options, u.selected); choice != "" {
		return choice
	}
	return ""
}

// selectChoice moves the highlighted row to one backing choice when possible.
func (u *updateScreen) selectChoice(choice string) bool {
	if u == nil {
		return false
	}
	choice = strings.TrimSpace(choice)
	if choice == "" {
		return false
	}
	for index, item := range u.list.Items() {
		row, ok := item.(updateListItem)
		if !ok {
			continue
		}
		if strings.TrimSpace(row.value) == choice {
			u.list.Select(index)
			u.choice = choice
			return true
		}
	}
	return false
}

// selectedCount reports how many grouped targets are currently marked for update.
func (u *updateScreen) selectedCount() int {
	if u == nil || len(u.selected) == 0 {
		return 0
	}
	return len(u.selected)
}

// selectableChoices returns actionable target IDs in picker order.
func (u *updateScreen) selectableChoices() []string {
	if u == nil || len(u.options) == 0 {
		return nil
	}
	choices := make([]string, 0, len(u.options))
	seen := map[string]struct{}{}
	for _, item := range u.list.VisibleItems() {
		row, ok := item.(updateListItem)
		if !ok || !row.selectable {
			continue
		}
		targetID := strings.TrimSpace(row.value)
		if targetID == "" {
			continue
		}
		if _, ok := seen[targetID]; ok {
			continue
		}
		seen[targetID] = struct{}{}
		choices = append(choices, targetID)
	}
	return choices
}

// selectedChoicesMatch reports whether the current selection exactly matches one set of selectable choices.
func selectedChoicesMatch(selected map[string]struct{}, choices []string) bool {
	if len(selected) != len(choices) {
		return false
	}
	for _, choice := range choices {
		if _, ok := selected[choice]; !ok {
			return false
		}
	}
	return true
}

// selectedTargetIDs returns selected target IDs in list order.
func (u *updateScreen) selectedTargetIDs() []string {
	if u == nil || len(u.selected) == 0 {
		return nil
	}
	targetIDs := make([]string, 0, len(u.selected))
	for _, option := range u.options {
		targetID := strings.TrimSpace(option.TargetID)
		if targetID == "" {
			continue
		}
		if _, ok := u.selected[targetID]; ok {
			targetIDs = append(targetIDs, targetID)
		}
	}
	return targetIDs
}

// selectedOptions returns the selected options in picker order.
func (u *updateScreen) selectedOptions() []UpdateArtifactOption {
	if u == nil || len(u.selected) == 0 {
		return nil
	}
	selected := make([]UpdateArtifactOption, 0, len(u.selected))
	for _, option := range u.options {
		if _, ok := u.selected[strings.TrimSpace(option.TargetID)]; ok {
			selected = append(selected, option)
		}
	}
	return selected
}

// renderUpdateOptionSummary formats one selected update row for the confirmation view.
func renderUpdateOptionSummary(option UpdateArtifactOption) string {
	label := strings.TrimSpace(option.Display)
	if label == "" {
		label = strings.TrimSpace(option.TargetID)
	}
	parts := []string{label}
	if option.LineageCount > 0 {
		parts = append(parts, fmt.Sprintf("lineages=%d", option.LineageCount))
	}
	if option.ActionableCount > 0 {
		parts = append(parts, fmt.Sprintf("actionable=%d", option.ActionableCount))
	}
	if mode := strings.TrimSpace(option.Mode); mode != "" {
		parts = append(parts, "mode="+mode)
	}
	if action := strings.TrimSpace(option.ActionClass); action != "" {
		parts = append(parts, "action="+action)
	}
	if ref := strings.TrimSpace(option.RequestedRef); ref != "" {
		parts = append(parts, "ref="+ref)
	}
	if commit := updateShortHash(strings.TrimSpace(option.TargetCommit)); commit != "" {
		parts = append(parts, "commit="+commit)
	}
	if reason := strings.TrimSpace(option.Reason); reason != "" {
		parts = append(parts, reason)
	}
	if source := strings.TrimSpace(option.SourceChoice); source != "" {
		parts = append(parts, "source="+source)
	}
	if option.SourceChoiceRequired {
		parts = append(parts, "choose source")
	}
	if !option.Selectable {
		parts = append(parts, "unavailable")
	}
	return strings.Join(parts, "  ")
}

// updateListItems converts update options into list items with selection state.
func updateListItems(options []UpdateArtifactOption, selected map[string]struct{}) []list.Item {
	items := make([]list.Item, 0, len(options))
	for _, option := range options {
		items = append(items, updateListItem{
			value:      strings.TrimSpace(option.TargetID),
			label:      updateOptionLabel(option),
			subtitle:   updateOptionSubtitle(option),
			selectable: option.Selectable,
			selected:   isUpdateOptionSelected(option, selected),
		})
	}
	return items
}

// updateOptionLabel formats one row label for the update picker.
func updateOptionLabel(option UpdateArtifactOption) string {
	label := strings.TrimSpace(option.Display)
	if label == "" {
		label = strings.TrimSpace(option.TargetID)
	}
	return label
}

// updateOptionSubtitle formats the descriptive subline for one update row.
func updateOptionSubtitle(option UpdateArtifactOption) string {
	parts := []string{}
	if option.LineageCount > 0 {
		parts = append(parts, fmt.Sprintf("lineages=%d", option.LineageCount))
	}
	if option.ActionableCount > 0 {
		parts = append(parts, fmt.Sprintf("actionable=%d", option.ActionableCount))
	}
	if mode := strings.TrimSpace(option.Mode); mode != "" {
		parts = append(parts, "mode="+mode)
	}
	if action := strings.TrimSpace(option.ActionClass); action != "" {
		parts = append(parts, "action="+action)
	}
	if ref := strings.TrimSpace(option.RequestedRef); ref != "" {
		parts = append(parts, "ref="+ref)
	}
	if commit := updateShortHash(strings.TrimSpace(option.TargetCommit)); commit != "" {
		parts = append(parts, "commit="+commit)
	}
	if reason := strings.TrimSpace(option.Reason); reason != "" {
		parts = append(parts, reason)
	}
	if source := strings.TrimSpace(option.SourceChoice); source != "" {
		parts = append(parts, "source="+source)
	}
	if option.SourceChoiceRequired {
		parts = append(parts, "choose source")
	}
	if !option.Selectable {
		parts = append(parts, "unavailable")
	}
	return strings.Join(parts, "  ")
}

// isUpdateOptionSelected reports whether one option is currently marked.
func isUpdateOptionSelected(option UpdateArtifactOption, selected map[string]struct{}) bool {
	if len(selected) == 0 {
		return false
	}
	_, ok := selected[strings.TrimSpace(option.TargetID)]
	return ok
}

// firstSelectableUpdateChoice returns the first selectable row value.
func firstSelectableUpdateChoice(options []UpdateArtifactOption, selected map[string]struct{}) string {
	_ = selected
	for _, option := range options {
		if !option.Selectable {
			continue
		}
		return strings.TrimSpace(option.TargetID)
	}
	return ""
}

// updateOptionsStableSort sorts rows in a predictable, user-friendly order.
func updateOptionsStableSort(options []UpdateArtifactOption) {
	sort.SliceStable(options, func(left int, right int) bool {
		leftLabel := strings.ToLower(strings.TrimSpace(options[left].Display))
		rightLabel := strings.ToLower(strings.TrimSpace(options[right].Display))
		if leftLabel != rightLabel {
			return leftLabel < rightLabel
		}
		return strings.ToLower(strings.TrimSpace(options[left].TargetID)) < strings.ToLower(strings.TrimSpace(options[right].TargetID))
	})
}

// loadUpdateOptionsCmd asynchronously loads update picker rows through the service.
func loadUpdateOptionsCmd(service Service) tea.Cmd {
	return func() tea.Msg {
		if service == nil {
			return updateOptionsLoadedMsg{err: fmt.Errorf("update service is unavailable")}
		}
		options, err := service.UpdateArtifactOptions(context.Background())
		return updateOptionsLoadedMsg{
			options: options,
			err:     err,
		}
	}
}

// disabledChoiceModal explains why the current row cannot be selected for update execution.
func (u *updateScreen) disabledChoiceModal() tea.Cmd {
	if u == nil {
		return nil
	}
	title := "Update unavailable"
	body := []string{"Choose one target with an actionable update plan, or press esc to go back."}
	if u.loadErr != nil {
		title = "Unable to load updates"
		body = []string{u.loadErr.Error()}
	} else if option, ok := u.optionForChoice(u.selectedChoice()); ok {
		if reason := updateUnavailableSummary(option); reason != "" {
			body = []string{
				reason,
				"",
				"Choose one target with an actionable update plan, or press esc to go back.",
			}
		}
	}
	return openModalCmd(newErrorModal(title, body, "update-disabled-choice"))
}

// updateUnavailableSummary trims unavailable-row copy for the generic picker modal.
func updateUnavailableSummary(option UpdateArtifactOption) string {
	if strings.TrimSpace(option.ActionClass) == "blocked" {
		return updatePolicyModalSummary(option)
	}
	if reason := strings.TrimSpace(option.Reason); reason != "" {
		return reason
	}
	if !option.Selectable {
		return "This target is not currently actionable."
	}
	return ""
}

// handleModalResult processes update-screen modal decisions that are not owned by the app shell.
func (u *updateScreen) handleModalResult(msg modalResultMsg) (screen, tea.Cmd) {
	if u == nil {
		return u, nil
	}
	if msg.ID != updatePolicyModalID {
		if msg.ID != updateSourceModalID {
			return u, nil
		}
		return u, u.handleSourceChoiceModalResult(msg)
	}
	policyRef := strings.TrimSpace(u.policyRef)
	u.policyRef = ""
	if !msg.Confirmed {
		return u, nil
	}
	if policyRef == "" {
		return u, openModalCmd(newErrorModal(
			"Choose a lineage",
			[]string{"Pick one target with exactly one editable lineage before changing update policy."},
			"update-policy-missing-lineage",
		))
	}
	mode := strings.TrimSpace(msg.Choice)
	if mode == "" {
		return u, openModalCmd(newErrorModal(
			"Choose a policy",
			[]string{"Pick one update policy mode before continuing."},
			"update-policy-missing-mode",
		))
	}
	return u, u.startPolicyUpdate(policyRef, mode)
}

// selectedSourceChoices returns the currently accepted grouped-target source choices.
func (u *updateScreen) selectedSourceChoices() map[string]string {
	if u == nil || len(u.sourceChoices) == 0 {
		return nil
	}
	selected := make(map[string]string, len(u.sourceChoices))
	for _, option := range u.options {
		targetID := strings.TrimSpace(option.TargetID)
		if _, ok := u.selected[targetID]; !ok {
			continue
		}
		if choice := strings.TrimSpace(u.sourceChoices[targetID]); choice != "" {
			selected[targetID] = choice
		}
	}
	return selected
}

// ensureSelectedSourceChoice opens the source-choice modal for the highlighted row when required.
func (u *updateScreen) ensureSelectedSourceChoice() tea.Cmd {
	if u == nil {
		return nil
	}
	option, ok := u.optionForChoice(u.selectedChoice())
	if !ok || !option.SourceChoiceRequired {
		return nil
	}
	if strings.TrimSpace(u.sourceChoices[strings.TrimSpace(option.TargetID)]) != "" {
		return nil
	}
	return u.openSourceChoiceModal()
}

// ensureSelectedSourceChoicesForBatch verifies every selected row already has a required source decision.
func (u *updateScreen) ensureSelectedSourceChoicesForBatch() tea.Cmd {
	if u == nil {
		return nil
	}
	missing := make([]string, 0, 1)
	for _, option := range u.selectedOptions() {
		if !option.SourceChoiceRequired {
			continue
		}
		if strings.TrimSpace(u.sourceChoices[strings.TrimSpace(option.TargetID)]) != "" {
			continue
		}
		missing = append(missing, strings.TrimSpace(option.Display))
	}
	if len(missing) == 0 {
		return nil
	}
	return openModalCmd(newErrorModal(
		"Choose update source",
		[]string{
			"One or more selected targets still need an explicit local-vs-remote choice.",
			"",
			strings.Join(missing, "\n"),
			"",
			"Highlight each target and press s to choose local HEAD or the tracked remote target.",
		},
		"update-source-missing",
	))
}

// openSourceChoiceModal opens one modal for adopting local HEAD or the tracked remote target for the highlighted row.
func (u *updateScreen) openSourceChoiceModal() tea.Cmd {
	if u == nil {
		return nil
	}
	choice := strings.TrimSpace(u.selectedChoice())
	if choice == "" || choice == updateEmptyChoice {
		return openModalCmd(newErrorModal(
			"Choose a target",
			[]string{"Highlight one repo/branch target before choosing a source."},
			"update-source-empty",
		))
	}
	option, ok := u.optionForChoice(choice)
	if !ok {
		return openModalCmd(newErrorModal(
			"Choose a target",
			[]string{"The highlighted update target is no longer available."},
			"update-source-missing",
		))
	}
	if strings.TrimSpace(option.LocalSourceDir) == "" {
		return openModalCmd(newErrorModal(
			"Local source unavailable",
			[]string{"No matching local checkout was found for the highlighted lineage."},
			"update-source-unavailable",
		))
	}
	selection := 1
	if strings.TrimSpace(u.sourceChoices[strings.TrimSpace(option.TargetID)]) == updateSourceChoiceLocalValue {
		selection = 0
	}
	return openModalCmd(newMenuModalWithSelection(
		"Choose update source",
		updateSourceModalBody(option),
		[]modalOption{
			{Label: "Use local checkout HEAD", Value: updateSourceChoiceLocalValue},
			{Label: "Stay on tracked remote target", Value: updateSourceChoiceRemoteValue},
		},
		updateSourceModalID,
		selection,
	))
}

// handleSourceChoiceModalResult saves one local-vs-remote selection and refreshes the highlighted row.
func (u *updateScreen) handleSourceChoiceModalResult(msg modalResultMsg) tea.Cmd {
	if u == nil || !msg.Confirmed {
		return nil
	}
	option, ok := u.optionForChoice(u.selectedChoice())
	if !ok {
		return openModalCmd(newErrorModal(
			"Choose a target",
			[]string{"The highlighted update target is no longer available."},
			"update-source-missing",
		))
	}
	value := strings.TrimSpace(msg.Choice)
	switch value {
	case updateSourceChoiceLocalValue, updateSourceChoiceRemoteValue:
	default:
		return openModalCmd(newErrorModal(
			"Choose a source",
			[]string{"Pick either local HEAD or the tracked remote target."},
			"update-source-choice-missing",
		))
	}
	if u.sourceChoices == nil {
		u.sourceChoices = map[string]string{}
	}
	u.sourceChoices[strings.TrimSpace(option.TargetID)] = value
	if value == updateSourceChoiceLocalValue {
		option.SourceChoice = updateSourceChoiceLocalValue
	} else {
		option.SourceChoice = updateSourceChoiceRemoteValue
	}
	for index := range u.options {
		if strings.TrimSpace(u.options[index].TargetID) == strings.TrimSpace(option.TargetID) {
			u.options[index].SourceChoice = option.SourceChoice
			break
		}
	}
	return u.refreshListItems()
}

// updateSourceModalBody renders one concise local-vs-remote selection summary for the highlighted row.
func updateSourceModalBody(option UpdateArtifactOption) []string {
	body := []string{
		"Hylla found a matching local checkout for this lineage and needs an explicit update source choice.",
	}
	if relation := strings.TrimSpace(option.SourceRelation); relation != "" {
		body = append(body, "", "comparison: "+relation)
	}
	if option.LocalAhead > 0 || option.RemoteAhead > 0 {
		body = append(body, fmt.Sprintf("local +%d / remote +%d", option.LocalAhead, option.RemoteAhead))
	}
	if localCommit := updateShortHash(strings.TrimSpace(option.LocalCommit)); localCommit != "" {
		body = append(body, "local HEAD: "+localCommit)
	}
	if remoteCommit := updateShortHash(strings.TrimSpace(option.RemoteCommit)); remoteCommit != "" {
		body = append(body, "remote target: "+remoteCommit)
	}
	if sourceDir := strings.TrimSpace(option.LocalSourceDir); sourceDir != "" {
		body = append(body, "local checkout: "+sourceDir)
	}
	if reason := strings.TrimSpace(option.Reason); reason != "" {
		body = append(body, "", reason)
	}
	return body
}

// openPolicyChoiceModal opens one modal for adopting or editing the highlighted lineage policy.
func (u *updateScreen) openPolicyChoiceModal() tea.Cmd {
	if u == nil {
		return nil
	}
	choice := strings.TrimSpace(u.selectedChoice())
	if choice == "" || choice == updateEmptyChoice {
		return openModalCmd(newErrorModal(
			"Choose a target",
			[]string{"Highlight one repo/branch target before editing its update policy."},
			"update-policy-empty",
		))
	}
	option, ok := u.optionForChoice(choice)
	if !ok {
		return openModalCmd(newErrorModal(
			"Choose a target",
			[]string{"The highlighted update target is no longer available."},
			"update-policy-missing",
		))
	}
	if strings.TrimSpace(option.PolicyArtifactRef) == "" {
		body := []string{
			"This grouped target does not have one clear lineage to edit in-screen.",
			"Use the CLI `update-policy set --artifact-ref ...` path for ambiguous groups.",
		}
		lineageRefs := updatePolicyCandidateRefs(option)
		if len(lineageRefs) > 0 {
			body = append(body, "", "Candidate lineage refs:")
			body = append(body, lineageRefs...)
		}
		return openModalCmd(newErrorModal(
			"Policy edit unavailable",
			body,
			"update-policy-ambiguous",
		))
	}
	u.policyRef = strings.TrimSpace(option.PolicyArtifactRef)
	return openModalCmd(newMenuModalWithSelection(
		"Set update policy",
		updatePolicyModalBody(option),
		[]modalOption{
			{Label: "Track stable releases/tags", Value: updatePolicyChoiceStableRelease},
			{Label: "Track branch head", Value: updatePolicyChoiceFloatingBranch},
			{Label: "Pin current lineage", Value: updatePolicyChoicePinned},
		},
		updatePolicyModalID,
		updatePolicySelectionIndex(option),
	))
}

// updatePolicyModalBody builds the explanatory text for one update-policy modal.
func updatePolicyModalBody(option UpdateArtifactOption) []string {
	body := []string{}
	label := strings.TrimSpace(option.Display)
	if label == "" {
		label = strings.TrimSpace(option.TargetID)
	}
	if label != "" {
		body = append(body, label)
	}
	if option.LineageCount > 0 {
		body = append(body, fmt.Sprintf("This target groups %d lineage(s).", option.LineageCount))
	}
	if policyArtifactRef := strings.TrimSpace(option.PolicyArtifactRef); policyArtifactRef != "" && option.LineageCount > 1 {
		body = append(body, "Editable lineage: "+policyArtifactRef)
	}
	if summary := updatePolicyModalSummary(option); summary != "" {
		body = append(body, summary)
	}
	body = append(body, "", "Choose how the editable lineage under this target should advance during future update operations.")
	return body
}

// updatePolicyModalSummary trims picker state into concise modal copy.
func updatePolicyModalSummary(option UpdateArtifactOption) string {
	switch strings.TrimSpace(option.ActionClass) {
	case "confirm_required":
		if reason := strings.TrimSpace(option.Reason); reason != "" {
			return reason
		}
		return "One lineage in this target needs an explicit update policy before it can participate in update runs."
	case "blocked":
		return "This target currently has a blocked update plan. Choosing a different policy can change how future updates are resolved."
	case "no-op":
		return "This target does not currently require update work."
	default:
		if mode := strings.TrimSpace(option.Mode); mode != "" {
			return "Current mode: " + mode
		}
		return ""
	}
}

// updatePolicySelectionIndex picks the default modal selection for the highlighted lineage.
func updatePolicySelectionIndex(option UpdateArtifactOption) int {
	mode := strings.TrimSpace(option.PolicyMode)
	if mode == "" {
		mode = strings.TrimSpace(option.Mode)
	}
	switch mode {
	case updatePolicyChoiceFloatingBranch:
		return 1
	case updatePolicyChoicePinned:
		return 2
	case "":
		if strings.TrimSpace(option.ActionClass) == "confirm_required" && strings.TrimSpace(option.Branch) != "" {
			return 1
		}
		return 0
	default:
		return 0
	}
}

// updatePolicyCandidateRefs limits grouped lineage refs for ambiguous-policy modal copy.
func updatePolicyCandidateRefs(option UpdateArtifactOption) []string {
	refs := make([]string, 0, len(option.LineageRefs))
	for _, ref := range option.LineageRefs {
		if ref = strings.TrimSpace(ref); ref != "" {
			refs = append(refs, ref)
		}
		if len(refs) == 5 {
			break
		}
	}
	return refs
}

// startPolicyUpdate launches one work screen that persists the selected update-policy mode.
func (u *updateScreen) startPolicyUpdate(artifactRef string, mode string) tea.Cmd {
	if u == nil {
		return nil
	}
	if u.service == nil {
		return openModalCmd(newErrorModal(
			"Unable to save update policy",
			[]string{"The update service is unavailable."},
			"update-policy-service-missing",
		))
	}
	artifactRef = strings.TrimSpace(artifactRef)
	mode = strings.TrimSpace(mode)
	if artifactRef == "" || mode == "" {
		return openModalCmd(newErrorModal(
			"Unable to save update policy",
			[]string{"The selected editable lineage or policy mode was empty."},
			"update-policy-invalid-request",
		))
	}
	title := "Saving update policy"
	message := fmt.Sprintf("Saving %s for %s...", mode, artifactRef)
	successTitle := "Update policy saved"
	successBody := []string{
		fmt.Sprintf("Saved %s for %s.", mode, artifactRef),
		"The update manager was refreshed with the latest grouped update data.",
	}
	work := func() (tea.Cmd, error) {
		if err := u.service.SetUpdatePolicy(context.Background(), UpdatePolicyRequest{
			ArtifactRef: artifactRef,
			Mode:        mode,
		}); err != nil {
			return nil, err
		}
		return tea.Sequence(
			popScreenCmd(),
			replaceScreenCmd(newUpdateScreen(u.service)),
			openModalCmd(newErrorModal(successTitle, successBody, "update-policy-saved")),
		), nil
	}
	return pushScreenCmd(newWorkScreen(title, message, work))
}

// updateShortHash shortens commit hashes for compact picker and confirmation rendering.
func updateShortHash(value string) string {
	value = strings.TrimSpace(value)
	if len(value) <= updateShortHashLength {
		return value
	}
	return value[:updateShortHashLength]
}
