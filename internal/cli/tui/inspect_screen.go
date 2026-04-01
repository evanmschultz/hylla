// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/charmbracelet/bubbles/list"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"

	"github.com/evanmschultz/hylla/internal/core"
)

type inspectPhase int

const (
	inspectPhaseSource inspectPhase = iota
	inspectPhaseKnownRepoPicker
	inspectPhaseRuntime
)

const (
	// inspectRepoInputManual keeps manual owner/repo source entry enabled.
	inspectRepoInputManual = "manual"
	// inspectRepoInputKnown enables prior-ingested source selection.
	inspectRepoInputKnown = "known"
)

const (
	// inspectKnownRepoEmptyChoice is the placeholder value used when no prior repos exist.
	inspectKnownRepoEmptyChoice = "__inspect_known_repo_empty__"
)

// knownRepoPickerRow stores one rendered known-source picker row and its selectability.
type knownRepoPickerRow struct {
	value      string
	label      string
	selectable bool
}

// knownRepoPickerListItem is one list item backing the known-source picker list model.
type knownRepoPickerListItem struct {
	value      string
	label      string
	selectable bool
}

// FilterValue returns the search corpus used by list filtering.
func (item knownRepoPickerListItem) FilterValue() string {
	return strings.TrimSpace(item.label + " " + item.value)
}

// Title returns one rendered list row line.
func (item knownRepoPickerListItem) Title() string {
	return item.label
}

// Description returns one optional second line for the list row.
func (item knownRepoPickerListItem) Description() string {
	return ""
}

type inspectScreen struct {
	service               Service
	form                  *huh.Form
	width                 int
	height                int
	phase                 inspectPhase
	sourcePlan            InspectPlan
	source                string
	repoDir               string
	repoURL               string
	knownRepoInputMode    string
	knownRepoInput        string
	knownRepoConfirmed    bool
	knownRepoOptions      []KnownGitHubRepoOption
	knownRepoPickerChoice string
	knownRepoPickerRows   []knownRepoPickerRow
	knownRepoPickerList   list.Model
	branch                string
	version               string
	commitHash            string
	graphRef              string
	customAddr            string
	enrichmentMode        string
	advanced              bool
	advancedIn            InspectAdvanced
	summaryModelChoice    string
	summaryModelCustom    string
	embeddingModelChoice  string
	embeddingModelCustom  string
	lastSummaryProvider   string
}

// knownGitHubRepoInputProvider exposes optional known source suggestions for GitHub source entry.
type knownGitHubRepoInputProvider interface {
	// KnownGitHubRepoInputs returns known source suggestions as source-input values.
	KnownGitHubRepoInputs(ctx context.Context) ([]KnownGitHubRepoOption, error)
}

func newInspectScreen(service Service) screen {
	screen := &inspectScreen{
		service:            service,
		source:             "local",
		phase:              inspectPhaseSource,
		knownRepoInputMode: inspectRepoInputManual,
		enrichmentMode:     defaultInspectEnrichmentMode(service),
	}
	screen.buildForm()
	return screen
}

func newInspectRuntimeScreen(service Service, sourcePlan InspectPlan) screen {
	screen := &inspectScreen{
		service:            service,
		source:             "local",
		phase:              inspectPhaseRuntime,
		sourcePlan:         sourcePlan,
		knownRepoInputMode: inspectRepoInputManual,
		enrichmentMode:     defaultInspectEnrichmentMode(service),
	}
	screen.buildForm()
	return screen
}

// defaultInspectEnrichmentMode resolves the initial inspect enrichment mode from config defaults.
func defaultInspectEnrichmentMode(service Service) string {
	config := core.DefaultConfig()
	if service != nil {
		config = service.Config()
	}
	mode := strings.TrimSpace(config.Ingest.EnrichmentMode)
	if mode == "" {
		return core.EnrichmentModeEmbeddingsOnly
	}
	return mode
}

func (i *inspectScreen) ID() screenID { return screenInspect }

func (i *inspectScreen) Init() tea.Cmd {
	if i.phase == inspectPhaseKnownRepoPicker {
		return i.initKnownRepoPicker()
	}
	if i.form == nil {
		return nil
	}
	return i.form.Init()
}

func (i *inspectScreen) SetSize(width, height int) {
	i.width = width
	i.height = height
	i.applyLayoutSize()
}

func (i *inspectScreen) Help() string {
	return renderHelpLine(i.width, keyUpDownMove, keyEnterSelect, keyEscBack, keyCtrlCQuit)
}

func (i *inspectScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	if i.phase == inspectPhaseKnownRepoPicker {
		return i.updateKnownRepoPicker(msg)
	}
	if i.form == nil {
		return i, nil
	}
	previousRepoMode := i.knownRepoInputMode
	form, cmd := i.form.Update(msg)
	if updated, ok := form.(*huh.Form); ok {
		i.form = updated
	}
	if sourceCmd := i.handleSourceModeTransitions(previousRepoMode, msg); sourceCmd != nil || i.phase == inspectPhaseKnownRepoPicker || i.form == nil {
		return i, tea.Batch(cmd, sourceCmd)
	}
	if rebuild := i.maybeRebuildForProviderChange(); rebuild != nil {
		return i, rebuild
	}
	if i.form == nil {
		return i, cmd
	}
	if i.form.State == huh.StateCompleted {
		if i.phase == inspectPhaseSource {
			return i.handleSourceSubmit()
		}
		if i.phase == inspectPhaseKnownRepoPicker {
			return i.handleKnownRepoPickerSubmit()
		}
		return i.handleRuntimeSubmit()
	}
	return i, cmd
}

func (i *inspectScreen) View() string {
	if i.phase == inspectPhaseKnownRepoPicker {
		return i.knownRepoPickerView()
	}
	if i.form == nil {
		return ""
	}
	return screenFrameStyle().Render(strings.TrimRight(i.form.View(), "\n"))
}

// applyLayoutSize constrains whichever inspect phase is currently visible.
func (i *inspectScreen) applyLayoutSize() {
	if i == nil {
		return
	}
	if i.phase == inspectPhaseKnownRepoPicker {
		i.applyKnownRepoPickerSize()
		return
	}
	i.applyFormSize()
}

// applyFormSize constrains the inspect form to framed content dimensions.
func (i *inspectScreen) applyFormSize() {
	if i == nil || i.form == nil || i.width <= 0 || i.height <= 0 {
		return
	}
	i.form.WithWidth(screenFrameContentWidth(i.width))
	i.form.WithHeight(screenFrameContentHeight(i.height))
}

// applyKnownRepoPickerSize constrains known-repo picker controls to framed content dimensions.
func (i *inspectScreen) applyKnownRepoPickerSize() {
	if i == nil || i.phase != inspectPhaseKnownRepoPicker || i.width <= 0 || i.height <= 0 {
		return
	}
	contentWidth := screenFrameContentWidth(i.width)
	i.knownRepoPickerList.SetSize(contentWidth, knownRepoPickerListHeight(i.height))
}

func (i *inspectScreen) buildForm() {
	switch i.phase {
	case inspectPhaseKnownRepoPicker:
		i.buildKnownRepoPickerForm()
	case inspectPhaseRuntime:
		i.buildRuntimeForm()
	default:
		i.buildSourceForm()
	}
	i.applyLayoutSize()
}

func (i *inspectScreen) buildSourceForm() {
	if strings.TrimSpace(i.knownRepoInputMode) == "" {
		i.knownRepoInputMode = inspectRepoInputManual
	}
	i.knownRepoOptions = i.knownGitHubRepoOptions()
	i.form = huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Source input").
				Options(
					huh.NewOption("Local source directory", "local"),
					huh.NewOption("GitHub source URL", "github"),
				).
				Value(&i.source),
		).
			Title("Source input").
			Description("Choose a local source tree or GitHub source URL."),
		huh.NewGroup(
			huh.NewInput().
				Title("Source directory").
				Placeholder("/path/to/source").
				Value(&i.repoDir),
		).
			Title("Local source").
			Description("Path to the source root on disk.").
			WithHideFunc(func() bool { return i.source != "local" }),
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("GitHub source input").
				Options(
					huh.NewOption("Type owner/repo manually", inspectRepoInputManual),
					huh.NewOption("Pick prior ingested source", inspectRepoInputKnown),
				).
				Value(&i.knownRepoInputMode),
		).
			Title("GitHub source").
			Description("Choose manual entry or select from prior ingested sources.").
			WithHideFunc(func() bool { return i.source != "github" }),
		huh.NewGroup(
			huh.NewInput().
				Title("GitHub source (owner/repo)").
				Placeholder("org/repo").
				Value(&i.repoURL),
		).
			Title("GitHub source").
			Description("Enter owner/repo manually.").
			WithHideFunc(func() bool {
				return i.source != "github" || i.knownRepoInputMode != inspectRepoInputManual
			}),
		huh.NewGroup(
			huh.NewInput().
				Title("Branch (optional)").
				Placeholder("main").
				Value(&i.branch),
			huh.NewInput().
				Title("Version tag (optional)").
				Placeholder("v1.2.3").
				Value(&i.version),
			huh.NewInput().
				Title("Commit hash (optional)").
				Placeholder("a1b2c3d4").
				Value(&i.commitHash),
		).
			Title("Git refs").
			Description("Branch defaults to main. Set either a semver version tag or a commit hash (one at a time), or leave both empty to open the picker immediately.").
			WithHideFunc(func() bool { return i.source != "github" }),
	).WithShowHelp(false).WithShowErrors(false)
}

// knownGitHubRepoOptions loads known-repo options when the service supports suggestions.
func (i *inspectScreen) knownGitHubRepoOptions() []KnownGitHubRepoOption {
	options := []KnownGitHubRepoOption{}
	if i == nil || i.service == nil {
		return options
	}
	provider, ok := i.service.(knownGitHubRepoInputProvider)
	if !ok || provider == nil {
		return options
	}
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	knownRepos, err := provider.KnownGitHubRepoInputs(ctx)
	if err != nil {
		return options
	}
	seen := map[string]struct{}{}
	for _, knownRepo := range knownRepos {
		value := strings.TrimSpace(knownRepo.Input)
		if value == "" {
			continue
		}
		label := strings.TrimSpace(knownRepo.Display)
		if label == "" {
			label = value
		}
		key := strings.ToLower(value)
		if _, exists := seen[key]; exists {
			continue
		}
		seen[key] = struct{}{}
		options = append(options, KnownGitHubRepoOption{
			Input:   value,
			Display: label,
		})
	}
	return options
}

// handleSourceModeTransitions opens the prior-repo picker when source-mode input toggles require it.
func (i *inspectScreen) handleSourceModeTransitions(previousMode string, msg tea.Msg) tea.Cmd {
	if i == nil || i.phase != inspectPhaseSource || i.source != "github" {
		return nil
	}
	if strings.TrimSpace(i.knownRepoInputMode) == "" {
		i.knownRepoInputMode = inspectRepoInputManual
	}
	key, ok := msg.(tea.KeyMsg)
	keyEnter := ok && strings.TrimSpace(key.String()) == "enter"
	if previousMode != i.knownRepoInputMode {
		if i.knownRepoInputMode == inspectRepoInputKnown {
			i.repoURL = ""
			i.knownRepoConfirmed = false
			if !keyEnter {
				return nil
			}
			return i.beginKnownRepoPicker()
		}
		if i.knownRepoInputMode == inspectRepoInputManual && strings.TrimSpace(i.repoURL) == "" {
			i.repoURL = strings.TrimSpace(i.knownRepoInput)
		}
		if i.knownRepoInputMode == inspectRepoInputManual {
			i.knownRepoConfirmed = false
		}
	}
	if i.knownRepoInputMode != inspectRepoInputKnown {
		return nil
	}
	if keyEnter {
		knownRepoSelection := strings.TrimSpace(i.knownRepoInput)
		if !i.knownRepoConfirmed || !isKnownRepoPickerChoiceSelectable(knownRepoSelection) {
			i.knownRepoConfirmed = false
			return i.beginKnownRepoPicker()
		}
	}
	return nil
}

// beginKnownRepoPicker transitions source setup into the full-screen known-repo picker.
func (i *inspectScreen) beginKnownRepoPicker() tea.Cmd {
	if i == nil {
		return nil
	}
	i.phase = inspectPhaseKnownRepoPicker
	i.knownRepoPickerChoice = ""
	i.buildForm()
	return i.initKnownRepoPicker()
}

// initKnownRepoPicker initializes state for the known-repo picker phase.
func (i *inspectScreen) initKnownRepoPicker() tea.Cmd {
	_ = i
	return nil
}

// updateKnownRepoPicker handles non-form picker interactions via the list model.
func (i *inspectScreen) updateKnownRepoPicker(msg tea.Msg) (screen, tea.Cmd) {
	if i == nil {
		return i, nil
	}
	if key, ok := msg.(tea.KeyMsg); ok && strings.TrimSpace(key.String()) == "enter" && !i.knownRepoPickerList.SettingFilter() {
		i.knownRepoPickerChoice = strings.TrimSpace(i.selectedKnownRepoPickerChoice())
		return i.handleKnownRepoPickerSubmit()
	}
	updatedList, listCmd := i.knownRepoPickerList.Update(msg)
	i.knownRepoPickerList = updatedList
	if choice := i.selectedKnownRepoPickerChoice(); strings.TrimSpace(choice) != "" {
		i.knownRepoPickerChoice = choice
	} else {
		i.knownRepoPickerChoice = ""
	}
	return i, listCmd
}

// knownRepoPickerView renders the full-screen prior-ingested repo picker.
func (i *inspectScreen) knownRepoPickerView() string {
	if i == nil {
		return ""
	}
	content := strings.Join([]string{
		titleStyle().Render("Prior ingested sources"),
		bulletStyle().Render("Select one GitHub source to continue. Press / for fuzzy filter, then Enter to apply."),
		i.knownRepoPickerList.View(),
	}, "\n\n")
	return screenFrameStyle().Render(strings.TrimRight(content, "\n"))
}

// buildKnownRepoPickerForm builds list-backed state for the full-screen known-repo picker phase.
func (i *inspectScreen) buildKnownRepoPickerForm() {
	i.form = nil
	i.knownRepoOptions = i.knownGitHubRepoOptions()
	i.knownRepoPickerRows = buildKnownRepoPickerRows(i.knownRepoOptions)

	delegate := list.NewDefaultDelegate()
	delegate.ShowDescription = false
	delegate.SetSpacing(0)
	delegate.Styles.NormalTitle = plainOptionStyle().PaddingLeft(2)
	delegate.Styles.SelectedTitle = selectedOptionStyle().PaddingLeft(1)
	delegate.Styles.DimmedTitle = bulletStyle().PaddingLeft(2)

	items := knownRepoPickerListItems(i.knownRepoPickerRows)
	i.knownRepoPickerList = list.New(items, delegate, 0, 0)
	i.knownRepoPickerList.SetShowTitle(false)
	i.knownRepoPickerList.SetShowStatusBar(false)
	i.knownRepoPickerList.SetShowHelp(false)
	i.knownRepoPickerList.SetShowPagination(false)
	i.knownRepoPickerList.SetShowFilter(true)
	i.knownRepoPickerList.SetFilteringEnabled(true)
	i.knownRepoPickerList.DisableQuitKeybindings()
	i.knownRepoPickerList.Styles.NoItems = bulletStyle()
	i.knownRepoPickerList.FilterInput.Prompt = "Filter (fzf-style): "
	i.knownRepoPickerList.FilterInput.Placeholder = "Press / to fuzzy-find sources"
	i.knownRepoPickerList.FilterInput.CharLimit = 512
	i.knownRepoPickerList.Filter = knownRepoPickerFilterRanks
	i.knownRepoPickerList.SetFilterState(list.Unfiltered)
	if choice := firstSelectableKnownRepoPickerChoice(i.knownRepoPickerRows); choice != "" {
		if index := knownRepoPickerChoiceIndex(i.knownRepoPickerRows, choice); index >= 0 {
			i.knownRepoPickerList.Select(index)
			i.knownRepoPickerChoice = choice
		}
	}
	i.applyKnownRepoPickerSize()
}

// handleKnownRepoPickerSubmit stores one selected known repo and resumes GitHub source planning.
func (i *inspectScreen) handleKnownRepoPickerSubmit() (screen, tea.Cmd) {
	if i == nil {
		return i, nil
	}
	choice := strings.TrimSpace(i.knownRepoPickerChoice)
	if choice == "" || choice == inspectKnownRepoEmptyChoice {
		i.knownRepoConfirmed = false
		resetCmd := i.resetForm()
		return i, tea.Batch(
			resetCmd,
			openModalCmd(newErrorModal(
				"Pick a source",
				[]string{"Choose one GitHub source from the list, or press esc to go back."},
				"inspect-known-repo-empty",
			)),
		)
	}
	if !isKnownRepoPickerChoiceSelectable(choice) {
		i.knownRepoConfirmed = false
		resetCmd := i.resetForm()
		return i, tea.Batch(
			resetCmd,
			openModalCmd(newErrorModal(
				"Unsupported source row",
				[]string{"This row is not a GitHub owner/repo source entry. Choose a GitHub row or press esc to go back."},
				"inspect-known-repo-unsupported",
			)),
		)
	}
	i.knownRepoInputMode = inspectRepoInputKnown
	i.knownRepoInput = choice
	i.knownRepoConfirmed = true
	i.repoURL = ""
	plan, err := i.buildSourcePlan()
	if err != nil {
		i.knownRepoConfirmed = false
		resetCmd := i.resetForm()
		return i, tea.Batch(
			resetCmd,
			openModalCmd(newErrorModal(
				"Ingest failed",
				[]string{err.Error()},
				"inspect-error",
			)),
		)
	}
	// Keep this screen in picker mode so Esc from branch/version returns here first.
	i.buildForm()
	return i, i.handleGitHubSourcePlan(plan)
}

// selectedKnownRepoPickerChoice returns one currently highlighted picker row value.
func (i *inspectScreen) selectedKnownRepoPickerChoice() string {
	if i == nil {
		return ""
	}
	selected := i.knownRepoPickerList.SelectedItem()
	item, ok := selected.(knownRepoPickerListItem)
	if !ok {
		return ""
	}
	return strings.TrimSpace(item.value)
}

// buildKnownRepoPickerRows shapes and sorts known repo rows for list rendering.
func buildKnownRepoPickerRows(options []KnownGitHubRepoOption) []knownRepoPickerRow {
	rows := make([]knownRepoPickerRow, 0, len(options))
	for _, knownRepo := range options {
		value := strings.TrimSpace(knownRepo.Input)
		if value == "" {
			continue
		}
		label := strings.TrimSpace(knownRepo.Display)
		if label == "" {
			label = value
		}
		selectable := isKnownRepoPickerChoiceSelectable(value)
		if !selectable {
			label = fmt.Sprintf("%s (not selectable in GitHub source flow)", label)
		}
		rows = append(rows, knownRepoPickerRow{
			value:      value,
			label:      label,
			selectable: selectable,
		})
	}
	sort.Slice(rows, func(left int, right int) bool {
		if rows[left].selectable != rows[right].selectable {
			return rows[left].selectable
		}
		leftLabel := strings.ToLower(strings.TrimSpace(rows[left].label))
		rightLabel := strings.ToLower(strings.TrimSpace(rows[right].label))
		if leftLabel == rightLabel {
			return strings.ToLower(strings.TrimSpace(rows[left].value)) < strings.ToLower(strings.TrimSpace(rows[right].value))
		}
		return leftLabel < rightLabel
	})
	if len(rows) == 0 {
		return []knownRepoPickerRow{
			{
				value:      inspectKnownRepoEmptyChoice,
				label:      "No prior ingested repos found",
				selectable: false,
			},
		}
	}
	return rows
}

// knownRepoPickerListItems maps picker rows into `bubbles/list` items.
func knownRepoPickerListItems(rows []knownRepoPickerRow) []list.Item {
	items := make([]list.Item, 0, len(rows))
	for _, row := range rows {
		items = append(items, knownRepoPickerListItem{
			value:      strings.TrimSpace(row.value),
			label:      strings.TrimSpace(row.label),
			selectable: row.selectable,
		})
	}
	return items
}

// knownRepoPickerChoiceIndex reports one row index for a choice value.
func knownRepoPickerChoiceIndex(rows []knownRepoPickerRow, value string) int {
	value = strings.TrimSpace(value)
	for index, row := range rows {
		if strings.TrimSpace(row.value) == value {
			return index
		}
	}
	return -1
}

// firstSelectableKnownRepoPickerChoice returns the first GitHub-selectable picker value.
func firstSelectableKnownRepoPickerChoice(rows []knownRepoPickerRow) string {
	for _, row := range rows {
		value := strings.TrimSpace(row.value)
		if !row.selectable || !isKnownRepoPickerChoiceSelectable(value) {
			continue
		}
		return value
	}
	return ""
}

// isKnownRepoPickerChoiceSelectable reports whether one picker value can be normalized to GitHub.
func isKnownRepoPickerChoiceSelectable(value string) bool {
	_, err := normalizeGitHubRepoInput(value)
	return err == nil
}

// knownRepoPickerFilterRanks applies fzf-like matching while preserving original row order.
func knownRepoPickerFilterRanks(term string, targets []string) []list.Rank {
	term = strings.TrimSpace(term)
	if term == "" {
		ranks := make([]list.Rank, 0, len(targets))
		for index := range targets {
			ranks = append(ranks, list.Rank{Index: index})
		}
		return ranks
	}
	ranks := make([]list.Rank, 0, len(targets))
	for index, target := range targets {
		if !fzfLikeQueryMatch(target, term) {
			continue
		}
		ranks = append(ranks, list.Rank{Index: index})
	}
	return ranks
}

// knownRepoPickerListHeight computes one stable full-height viewport for the picker list.
func knownRepoPickerListHeight(screenHeight int) int {
	const (
		// knownRepoPickerMinRows keeps the select usable on very small terminals.
		knownRepoPickerMinRows = 3
		// knownRepoPickerDefaultRows is used before we know terminal height.
		knownRepoPickerDefaultRows = 12
		// knownRepoPickerHeaderReserve estimates rows consumed by titles, filter input, and framing.
		knownRepoPickerHeaderReserve = 8
	)
	maxRows := knownRepoPickerDefaultRows
	if screenHeight > 0 {
		contentHeight := screenFrameContentHeight(screenHeight)
		if contentHeight > knownRepoPickerHeaderReserve {
			maxRows = contentHeight - knownRepoPickerHeaderReserve
		}
	}
	if maxRows < knownRepoPickerMinRows {
		maxRows = knownRepoPickerMinRows
	}
	return maxRows
}

func (i *inspectScreen) buildRuntimeForm() {
	graphs, _ := i.service.DgraphGraphOptions(context.Background())
	graphs = dedupeGraphOptions(graphs)
	graphOptions := []huh.Option[string]{}
	for _, graph := range graphs {
		label := graph.Label
		if strings.TrimSpace(label) == "" {
			label = graph.Name
		}
		graphOptions = append(graphOptions, huh.NewOption(label, graph.Name))
	}
	graphCount := len(graphOptions)
	graphOptions = append(graphOptions, huh.NewOption("Custom address", "custom"))
	if i.graphRef == "" && len(graphOptions) > 0 {
		i.graphRef = graphOptions[0].Value
	}
	config := core.DefaultConfig()
	if i.service != nil {
		config = i.service.Config()
	}
	summaryProviderRef := i.summaryProviderRef(config)
	if i.lastSummaryProvider == "" {
		i.lastSummaryProvider = summaryProviderRef
	}
	allowlist := allowlistForService(i.service)
	summaryModels := modelsForProvider(config, summaryProviderRef, allowlist)
	embeddingProviderRef := strings.TrimSpace(config.Embedding.ProviderRef)
	embeddingModels := modelsForProvider(config, embeddingProviderRef, allowlist)
	seedModelChoice(&i.summaryModelChoice, &i.summaryModelCustom, i.advancedIn.SummaryModel, summaryModels)
	seedModelChoice(&i.embeddingModelChoice, &i.embeddingModelCustom, i.advancedIn.EmbeddingModel, embeddingModels)
	normalizeModelChoice(&i.summaryModelChoice, &i.summaryModelCustom, summaryModels)
	normalizeModelChoice(&i.embeddingModelChoice, &i.embeddingModelCustom, embeddingModels)
	summaryProviderOptions := buildProviderOptions(config, strings.TrimSpace(config.Enrichment.ProviderRef))
	summaryModelOptions := buildModelOptions(strings.TrimSpace(config.Enrichment.Model), summaryModels)
	embeddingModelOptions := buildModelOptions(strings.TrimSpace(config.Embedding.Model), embeddingModels)
	i.form = huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Dgraph graph").
				Options(graphOptions...).
				Value(&i.graphRef),
		).
			Title("Dgraph graph").
			Description(func() string {
				if graphCount == 0 {
					return "No running Dgraph graphs detected. Start Dgraph from the main menu, or select Custom address."
				}
				return "Select the Dgraph graph to ingest into. Return to the main menu to start Dgraph if needed."
			}()),
		huh.NewGroup(
			huh.NewInput().
				Title("Custom Dgraph address").
				Placeholder("localhost:9080").
				Value(&i.customAddr),
		).
			Title("Custom Dgraph address").
			Description("Overrides the selected graph with a direct Dgraph address.").
			WithHideFunc(func() bool { return i.graphRef != "custom" }),
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Enrichment mode").
				Options(
					huh.NewOption("Embeddings only", core.EnrichmentModeEmbeddingsOnly),
					huh.NewOption("Full enrichment", core.EnrichmentModeFull),
					huh.NewOption("Structural only", core.EnrichmentModeStructuralOnly),
				).
				Value(&i.enrichmentMode),
		).
			Title("Enrichment").
			Description("Choose whether inspect stores structure only, structure plus embeddings, or structure plus full enrichment."),
		huh.NewGroup(
			huh.NewConfirm().
				Title("Configure advanced overrides?").
				Affirmative("Yes, set overrides").
				Negative("No, use config defaults").
				Value(&i.advanced),
		).
			Title("Advanced overrides").
			Description("Override artifact metadata, refs, and model selections."),
		huh.NewGroup(
			huh.NewInput().Title("Artifact ID override").Value(&i.advancedIn.ArtifactID),
			huh.NewInput().Title("Branch override").Value(&i.advancedIn.Branch),
			huh.NewInput().Title("Commit override").Value(&i.advancedIn.Commit),
			huh.NewInput().Title("Ref override").Value(&i.advancedIn.Ref),
			huh.NewInput().Title("Version override").Value(&i.advancedIn.Version),
			huh.NewInput().Title("Run ID override").Value(&i.advancedIn.RunID),
		).
			Title("Repo metadata overrides").
			Description("Leave any field empty to keep the default or config value.").
			WithHideFunc(func() bool { return !i.advanced }),
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Summary provider").
				Options(summaryProviderOptions...).
				Value(&i.advancedIn.SummaryProvider),
			huh.NewSelect[string]().
				Title("Summary model").
				Options(summaryModelOptions...).
				Value(&i.summaryModelChoice),
			huh.NewSelect[string]().
				Title("Embedding model").
				Options(embeddingModelOptions...).
				Value(&i.embeddingModelChoice),
		).
			Title("LLM overrides").
			Description("Select provider/model overrides, or choose the config defaults.").
			WithHideFunc(func() bool { return !i.advanced }),
		huh.NewGroup(
			huh.NewInput().
				Title("Custom summary model").
				Value(&i.summaryModelCustom),
		).
			Title("Custom summary model").
			Description("Enter a custom model name when needed.").
			WithHideFunc(func() bool { return !i.advanced || i.summaryModelChoice != "custom" }),
		huh.NewGroup(
			huh.NewInput().
				Title("Custom embedding model").
				Value(&i.embeddingModelCustom),
		).
			Title("Custom embedding model").
			Description("Enter a custom embedding model name when needed.").
			WithHideFunc(func() bool { return !i.advanced || i.embeddingModelChoice != "custom" }),
	).WithShowHelp(false).WithShowErrors(false)
}

func (i *inspectScreen) handleSourceSubmit() (screen, tea.Cmd) {
	plan, err := i.buildSourcePlan()
	if err != nil {
		resetCmd := i.resetForm()
		return i, tea.Batch(
			resetCmd,
			openModalCmd(newErrorModal(
				"Ingest failed",
				[]string{err.Error()},
				"inspect-error",
			)),
		)
	}
	resetCmd := i.resetForm()
	return i, tea.Batch(resetCmd, i.handleSourcePlan(plan))
}

func (i *inspectScreen) handleRuntimeSubmit() (screen, tea.Cmd) {
	plan, err := i.buildRuntimePlan()
	if err != nil {
		resetCmd := i.resetForm()
		return i, tea.Batch(
			resetCmd,
			openModalCmd(newErrorModal(
				"Ingest failed",
				[]string{err.Error()},
				"inspect-error",
			)),
		)
	}
	if err := i.validateEnrichmentAuth(plan); err != nil {
		resetCmd := i.resetForm()
		return i, tea.Batch(
			resetCmd,
			openModalCmd(newErrorModal(
				"Missing API key",
				[]string{err.Error()},
				"inspect-auth",
			)),
		)
	}
	resetCmd := i.resetForm()
	return i, tea.Batch(resetCmd, i.startInspect(plan))
}

func (i *inspectScreen) buildSourcePlan() (InspectPlan, error) {
	version := strings.TrimSpace(i.version)
	commitHash := strings.TrimSpace(i.commitHash)
	if version != "" && commitHash != "" {
		return InspectPlan{}, fmt.Errorf("choose either a version tag or a commit hash")
	}
	if version != "" {
		if err := validateSemverVersionTag(version); err != nil {
			return InspectPlan{}, err
		}
	}
	if commitHash != "" {
		if err := validateCommitHash(commitHash); err != nil {
			return InspectPlan{}, err
		}
	}
	plan := InspectPlan{
		SourceDir: strings.TrimSpace(i.repoDir),
		SourceURL: strings.TrimSpace(i.repoURL),
		Branch:    strings.TrimSpace(i.branch),
		Ref:       commitHash,
		Version:   version,
		Advanced:  i.advancedIn,
	}
	if plan.SourceDir != "" && plan.SourceURL != "" {
		if i.source == "github" {
			plan.SourceDir = ""
		} else {
			plan.SourceURL = ""
		}
	}
	if i.source == "local" {
		plan.SourceURL = ""
		plan.Branch = ""
		if plan.SourceDir == "" {
			return InspectPlan{}, fmt.Errorf("source directory is required")
		}
	} else {
		plan.SourceDir = ""
		repoInput, err := i.selectedGitHubRepoInput()
		if err != nil {
			return InspectPlan{}, err
		}
		plan.SourceURL = repoInput
		normalizedRepoURL, err := normalizeGitHubRepoInput(plan.SourceURL)
		if err != nil {
			return InspectPlan{}, err
		}
		plan.SourceURL = normalizedRepoURL
	}
	return plan, nil
}

func (i *inspectScreen) buildRuntimePlan() (InspectPlan, error) {
	plan := i.sourcePlan
	plan.GraphRef = strings.TrimSpace(i.graphRef)
	plan.DgraphAddr = strings.TrimSpace(i.customAddr)
	plan.EnrichmentMode = strings.TrimSpace(i.enrichmentMode)
	plan.Advanced = i.advancedIn
	plan.AdvancedSet = i.advanced
	if i.advanced {
		i.applyAdvancedModelOverrides()
		plan.Advanced = i.advancedIn
		advancedRef := strings.TrimSpace(i.advancedIn.Ref)
		advancedVersion := strings.TrimSpace(i.advancedIn.Version)
		advancedCommit := strings.TrimSpace(i.advancedIn.Commit)
		advancedBranch := strings.TrimSpace(i.advancedIn.Branch)
		sourceBranch := strings.TrimSpace(i.sourcePlan.Branch)
		if advancedBranch != "" &&
			!strings.EqualFold(advancedBranch, sourceBranch) &&
			advancedRef == "" &&
			advancedVersion == "" &&
			advancedCommit == "" &&
			(strings.TrimSpace(plan.Ref) != "" || strings.TrimSpace(plan.Version) != "" || len(plan.BatchVersions) > 0) {
			return InspectPlan{}, fmt.Errorf("changing branch in advanced options requires reselecting that branch's head, version tag, or commit")
		}
		if advancedVersion != "" {
			plan.Version = advancedVersion
			plan.Ref = ""
			plan.BatchVersions = nil
		}
		if advancedRef != "" {
			plan.Ref = advancedRef
			plan.Version = ""
			plan.BatchVersions = nil
		}
		plan.RunID = strings.TrimSpace(i.advancedIn.RunID)
		if advancedCommit != "" {
			plan.Ref = advancedCommit
			plan.Version = ""
			plan.BatchVersions = nil
		}
		if advancedBranch != "" {
			plan.Branch = advancedBranch
		}
	}
	if plan.GraphRef == "custom" {
		plan.GraphRef = ""
		if plan.DgraphAddr == "" {
			return InspectPlan{}, fmt.Errorf("custom Dgraph address is required (or return to select a graph)")
		}
	}
	if plan.GraphRef == "" && plan.DgraphAddr == "" {
		return InspectPlan{}, fmt.Errorf("no Dgraph graphs available; start Dgraph from the main menu")
	}
	if len(plan.BatchVersions) > 0 && (strings.TrimSpace(plan.Ref) != "" || strings.TrimSpace(plan.Version) != "") {
		return InspectPlan{}, fmt.Errorf("batch latest-for-all cannot be combined with a specific version tag or commit hash")
	}
	if strings.TrimSpace(plan.Ref) != "" && strings.TrimSpace(plan.Version) != "" {
		return InspectPlan{}, fmt.Errorf("choose either a version tag or a commit hash")
	}
	if version := strings.TrimSpace(plan.Version); version != "" {
		if err := validateSemverVersionTag(version); err != nil {
			return InspectPlan{}, err
		}
	}
	return plan, nil
}

func (i *inspectScreen) buildPlan() (InspectPlan, error) {
	if i.advanced {
		i.applyAdvancedModelOverrides()
	}
	version := strings.TrimSpace(i.version)
	commitHash := strings.TrimSpace(i.commitHash)
	if version != "" && commitHash != "" {
		return InspectPlan{}, fmt.Errorf("choose either a version tag or a commit hash")
	}
	if version != "" {
		if err := validateSemverVersionTag(version); err != nil {
			return InspectPlan{}, err
		}
	}
	if commitHash != "" {
		if err := validateCommitHash(commitHash); err != nil {
			return InspectPlan{}, err
		}
	}
	plan := InspectPlan{
		SourceDir:      strings.TrimSpace(i.repoDir),
		SourceURL:      strings.TrimSpace(i.repoURL),
		Branch:         strings.TrimSpace(i.branch),
		GraphRef:       strings.TrimSpace(i.graphRef),
		DgraphAddr:     strings.TrimSpace(i.customAddr),
		EnrichmentMode: strings.TrimSpace(i.enrichmentMode),
		Ref:            commitHash,
		Version:        version,
		Advanced:       i.advancedIn,
		AdvancedSet:    i.advanced,
	}
	if i.advanced {
		if ref := strings.TrimSpace(i.advancedIn.Ref); ref != "" {
			plan.Ref = ref
		}
		if version := strings.TrimSpace(i.advancedIn.Version); version != "" {
			plan.Version = version
		}
		plan.RunID = strings.TrimSpace(i.advancedIn.RunID)
		if plan.Ref == "" && strings.TrimSpace(i.advancedIn.Commit) != "" {
			plan.Ref = strings.TrimSpace(i.advancedIn.Commit)
		}
	}
	if plan.SourceDir != "" && plan.SourceURL != "" {
		if i.source == "github" {
			plan.SourceDir = ""
		} else {
			plan.SourceURL = ""
		}
	}
	if i.source == "local" {
		plan.SourceURL = ""
		plan.Branch = ""
		if plan.SourceDir == "" {
			return InspectPlan{}, fmt.Errorf("source directory is required")
		}
	} else {
		plan.SourceDir = ""
		repoInput, err := i.selectedGitHubRepoInput()
		if err != nil {
			return InspectPlan{}, err
		}
		plan.SourceURL = repoInput
		normalizedRepoURL, err := normalizeGitHubRepoInput(plan.SourceURL)
		if err != nil {
			return InspectPlan{}, err
		}
		plan.SourceURL = normalizedRepoURL
	}
	if plan.GraphRef == "custom" {
		plan.GraphRef = ""
		if plan.DgraphAddr == "" {
			return InspectPlan{}, fmt.Errorf("custom Dgraph address is required (or return to select a graph)")
		}
	}
	if plan.GraphRef == "" && plan.DgraphAddr == "" {
		return InspectPlan{}, fmt.Errorf("no Dgraph graphs available; start Dgraph from the main menu")
	}
	if strings.TrimSpace(plan.Ref) != "" && strings.TrimSpace(plan.Version) != "" {
		return InspectPlan{}, fmt.Errorf("choose either a version tag or a commit hash")
	}
	if version := strings.TrimSpace(plan.Version); version != "" {
		if err := validateSemverVersionTag(version); err != nil {
			return InspectPlan{}, err
		}
	}
	return plan, nil
}

// selectedGitHubRepoInput resolves source-phase GitHub repo input based on current entry mode.
func (i *inspectScreen) selectedGitHubRepoInput() (string, error) {
	if i == nil {
		return "", fmt.Errorf("GitHub source URL is required")
	}
	switch strings.TrimSpace(i.knownRepoInputMode) {
	case inspectRepoInputKnown:
		if !i.knownRepoConfirmed {
			return "", fmt.Errorf("select a prior ingested source")
		}
		repo := strings.TrimSpace(i.knownRepoInput)
		if repo == "" {
			return "", fmt.Errorf("select a prior ingested source")
		}
		return repo, nil
	default:
		repo := strings.TrimSpace(i.repoURL)
		// Preserve legacy tests/callers that still seed knownRepoInput directly.
		if repo == "" {
			repo = strings.TrimSpace(i.knownRepoInput)
		}
		if repo == "" {
			return "", fmt.Errorf("GitHub source URL is required")
		}
		return repo, nil
	}
}

// maybeRebuildForProviderChange refreshes model options when the summary provider changes.
func (i *inspectScreen) maybeRebuildForProviderChange() tea.Cmd {
	if i == nil || !i.advanced || i.service == nil {
		return nil
	}
	config := i.service.Config()
	providerRef := i.summaryProviderRef(config)
	if providerRef == i.lastSummaryProvider {
		return nil
	}
	i.lastSummaryProvider = providerRef
	i.summaryModelChoice = ""
	i.summaryModelCustom = ""
	i.buildForm()
	if i.form == nil {
		return nil
	}
	return i.form.Init()
}

// summaryProviderRef resolves the summary provider override or config default.
func (i *inspectScreen) summaryProviderRef(config core.Config) string {
	if i == nil {
		return strings.TrimSpace(config.Enrichment.ProviderRef)
	}
	if override := strings.TrimSpace(i.advancedIn.SummaryProvider); override != "" {
		return override
	}
	return strings.TrimSpace(config.Enrichment.ProviderRef)
}

// applyAdvancedModelOverrides writes resolved model overrides into the plan input.
func (i *inspectScreen) applyAdvancedModelOverrides() {
	if i == nil {
		return
	}
	i.advancedIn.SummaryModel = resolveModelChoice(i.summaryModelChoice, i.summaryModelCustom)
	i.advancedIn.EmbeddingModel = resolveModelChoice(i.embeddingModelChoice, i.embeddingModelCustom)
}

// resolveModelChoice resolves a model override from a select + custom input.
func resolveModelChoice(choice string, custom string) string {
	choice = strings.TrimSpace(choice)
	custom = strings.TrimSpace(custom)
	switch choice {
	case "custom":
		return custom
	case "":
		if custom != "" {
			return custom
		}
		return ""
	default:
		return choice
	}
}

// seedModelChoice initializes select/custom fields from an existing override.
func seedModelChoice(choice *string, custom *string, existing string, models []string) {
	if choice == nil || custom == nil {
		return
	}
	if strings.TrimSpace(*choice) != "" || strings.TrimSpace(*custom) != "" {
		return
	}
	existing = strings.TrimSpace(existing)
	if existing == "" {
		return
	}
	if modelInList(models, existing) {
		*choice = existing
		return
	}
	*choice = "custom"
	*custom = existing
}

// normalizeModelChoice clears invalid selections for the current model list.
func normalizeModelChoice(choice *string, custom *string, models []string) {
	if choice == nil || custom == nil {
		return
	}
	value := strings.TrimSpace(*choice)
	if value == "" || value == "custom" {
		return
	}
	if !modelInList(models, value) {
		*choice = ""
		*custom = ""
	}
}

// modelInList reports whether a model exists in a list.
func modelInList(models []string, value string) bool {
	value = strings.TrimSpace(value)
	if value == "" {
		return false
	}
	for _, model := range models {
		if strings.TrimSpace(model) == value {
			return true
		}
	}
	return false
}

// buildProviderOptions builds provider select options with a config default entry.
func buildProviderOptions(config core.Config, defaultRef string) []huh.Option[string] {
	options := []huh.Option[string]{}
	defaultRef = strings.TrimSpace(defaultRef)
	if defaultRef != "" {
		options = append(options, huh.NewOption(fmt.Sprintf("Use config default (%s)", defaultRef), ""))
	}
	names := make([]string, 0, len(config.Providers))
	for name := range config.Providers {
		names = append(names, name)
	}
	sort.Strings(names)
	for _, name := range names {
		provider := config.Providers[name]
		label := name
		if strings.TrimSpace(provider.Type) != "" {
			label = fmt.Sprintf("%s (%s)", name, provider.Type)
		}
		options = append(options, huh.NewOption(label, name))
	}
	if len(options) == 0 {
		options = append(options, huh.NewOption("No providers configured", ""))
	}
	return options
}

// buildModelOptions builds model select options with a config default entry.
func buildModelOptions(defaultModel string, models []string) []huh.Option[string] {
	options := []huh.Option[string]{}
	defaultModel = strings.TrimSpace(defaultModel)
	if defaultModel != "" {
		options = append(options, huh.NewOption(fmt.Sprintf("Use config default (%s)", defaultModel), ""))
	}
	for _, model := range models {
		model = strings.TrimSpace(model)
		if model == "" {
			continue
		}
		options = append(options, huh.NewOption(model, model))
	}
	options = append(options, huh.NewOption("Custom...", "custom"))
	return options
}

// validateEnrichmentAuth ensures required API keys are present for the selected inspect mode.
func (i *inspectScreen) validateEnrichmentAuth(plan InspectPlan) error {
	switch strings.TrimSpace(plan.EnrichmentMode) {
	case "", core.EnrichmentModeStructuralOnly:
		return nil
	}
	config := core.DefaultConfig()
	if i != nil && i.service != nil {
		config = i.service.Config()
	}
	summaryRef := strings.TrimSpace(plan.Advanced.SummaryProvider)
	if summaryRef == "" {
		summaryRef = strings.TrimSpace(config.Enrichment.ProviderRef)
	}
	embeddingRef := strings.TrimSpace(config.Embedding.ProviderRef)
	if embeddingRef == "" {
		return fmt.Errorf("embedding provider is not configured")
	}
	if strings.TrimSpace(plan.EnrichmentMode) == core.EnrichmentModeEmbeddingsOnly {
		return ensureProviderAuth(config, embeddingRef)
	}
	if summaryRef == "" {
		return fmt.Errorf("summary provider is not configured")
	}
	if summaryRef == embeddingRef {
		return ensureProviderAuth(config, summaryRef)
	}
	if err := ensureProviderAuth(config, summaryRef); err != nil {
		return fmt.Errorf("summary provider: %w", err)
	}
	if err := ensureProviderAuth(config, embeddingRef); err != nil {
		return fmt.Errorf("embedding provider: %w", err)
	}
	return nil
}

// handleSourcePlan resolves source-aware Git metadata before runtime selection.
func (i *inspectScreen) handleSourcePlan(plan InspectPlan) tea.Cmd {
	if i.service == nil {
		return nil
	}
	return pushScreenCmd(newWorkScreen(
		"Checking source refs",
		"Resolving branches, tags, and releases...",
		func() (tea.Cmd, error) {
			info, err := i.service.ResolveSourceVersion(context.Background(), plan)
			if err != nil {
				return nil, err
			}
			plan.RunID = strings.TrimSpace(info.RunID)
			if !info.GitRepo {
				return replaceScreenCmd(newInspectRuntimeScreen(i.service, plan)), nil
			}
			if strings.TrimSpace(plan.Branch) == "" {
				plan.Branch = strings.TrimSpace(info.DefaultBranch)
			}
			requestedRef, requestedIsVersion := requestedRefFromPlan(plan)
			if !info.Versioned && requestedRef != "" && !isLikelyGitHash(requestedRef) {
				return nil, fmt.Errorf("source has no semver tags; use a commit hash ref")
			}
			if shouldPromptVersion(info, requestedRef, requestedIsVersion) {
				return replaceScreenCmd(newInspectVersionScreenWithNext(
					i.service,
					plan,
					info,
					requestedRef,
					requestedIsVersion,
					func(selected InspectPlan) tea.Cmd {
						return pushScreenCmd(newInspectRuntimeScreen(i.service, selected))
					},
				)), nil
			}
			return replaceScreenCmd(newInspectRuntimeScreen(i.service, plan)), nil
		},
	))
}

// handleGitHubSourcePlan preserves legacy call sites while delegating to the generic source flow.
func (i *inspectScreen) handleGitHubSourcePlan(plan InspectPlan) tea.Cmd {
	return i.handleSourcePlan(plan)
}

// handleGitHubPlan preserves legacy test callsites while delegating to source-phase flow.
func (i *inspectScreen) handleGitHubPlan(plan InspectPlan) tea.Cmd {
	return i.handleSourcePlan(plan)
}

func (i *inspectScreen) startInspect(plan InspectPlan) tea.Cmd {
	return startInspectSelection(i.service, plan)
}

func requestedRefFromPlan(plan InspectPlan) (string, bool) {
	if len(plan.BatchVersions) > 0 {
		return "", false
	}
	if ref := strings.TrimSpace(plan.Ref); ref != "" {
		return ref, false
	}
	if version := strings.TrimSpace(plan.Version); version != "" {
		return version, true
	}
	return "", false
}

func shouldPromptVersion(info RepoVersionOptions, requestedRef string, requestedIsVersion bool) bool {
	_ = info
	_ = requestedIsVersion
	return strings.TrimSpace(requestedRef) == ""
}

// startInspectSelection starts one inspect run, or expands a batch module selection into multiple runs.
func startInspectSelection(service Service, plan InspectPlan) tea.Cmd {
	if service == nil {
		return openModalCmd(newErrorModal(
			"Ingest failed",
			[]string{"tui service is unavailable"},
			"inspect-error",
		))
	}
	if len(plan.BatchVersions) > 0 {
		instance, err := service.StartInspectBatch(context.Background(), plan)
		if err != nil {
			return openModalCmd(newErrorModal(
				"Ingest failed",
				[]string{err.Error()},
				"inspect-error",
			))
		}
		if instance == nil {
			return openModalCmd(newErrorModal(
				"Ingest failed",
				[]string{"inspect batch did not start"},
				"inspect-error",
			))
		}
		return selectWorkspaceProcessCmd("ingest", instance.ID)
	}
	instance, err := service.StartInspect(context.Background(), plan)
	if err != nil {
		return openModalCmd(newErrorModal(
			"Ingest failed",
			[]string{err.Error()},
			"inspect-error",
		))
	}
	if instance == nil {
		return openModalCmd(newErrorModal(
			"Ingest failed",
			[]string{"inspect did not start"},
			"inspect-error",
		))
	}
	return selectWorkspaceProcessCmd("ingest", instance.ID)
}

// expandBatchInspectPlans converts one batch selection into unique single-version inspect plans.
func expandBatchInspectPlans(plan InspectPlan) ([]InspectPlan, error) {
	versions := make([]string, 0, len(plan.BatchVersions))
	seen := map[string]struct{}{}
	for _, raw := range plan.BatchVersions {
		version := strings.TrimSpace(raw)
		if version == "" {
			continue
		}
		if _, ok := seen[version]; ok {
			continue
		}
		seen[version] = struct{}{}
		versions = append(versions, version)
	}
	if len(versions) == 0 {
		return nil, fmt.Errorf("no module versions were selected")
	}
	baseRunID := strings.TrimSpace(plan.RunID)
	if baseRunID == "" {
		baseRunID = fmt.Sprintf("inspect-%s", time.Now().UTC().Format("20060102T150405Z"))
	}
	plans := make([]InspectPlan, 0, len(versions))
	for index, version := range versions {
		next := plan
		next.BatchVersions = nil
		next.Version = version
		next.Ref = ""
		next.RunID = batchInspectRunID(baseRunID, version, index)
		plans = append(plans, next)
	}
	return plans, nil
}

// batchInspectRunID derives one child run id for a batch-expanded inspect plan.
func batchInspectRunID(baseRunID string, version string, index int) string {
	baseRunID = strings.TrimSpace(baseRunID)
	if baseRunID == "" {
		baseRunID = "inspect"
	}
	suffix := sanitizeInspectRunIDSegment(version)
	if suffix == "" {
		suffix = "batch"
	}
	return baseRunID + "-" + suffix + "-" + strconv.Itoa(index+1)
}

// sanitizeInspectRunIDSegment normalizes tag text into a safe inspect run id suffix.
func sanitizeInspectRunIDSegment(value string) string {
	value = strings.TrimSpace(strings.ToLower(value))
	if value == "" {
		return ""
	}
	var builder strings.Builder
	lastHyphen := false
	for _, r := range value {
		switch {
		case r >= 'a' && r <= 'z':
			builder.WriteRune(r)
			lastHyphen = false
		case r >= '0' && r <= '9':
			builder.WriteRune(r)
			lastHyphen = false
		default:
			if lastHyphen {
				continue
			}
			builder.WriteByte('-')
			lastHyphen = true
		}
	}
	result := strings.Trim(builder.String(), "-")
	if len(result) > 48 {
		result = strings.Trim(result[:48], "-")
	}
	return result
}

// resetForm rebuilds the form to clear completion state while preserving values.
func (i *inspectScreen) resetForm() tea.Cmd {
	i.buildForm()
	if i.phase == inspectPhaseKnownRepoPicker {
		return i.initKnownRepoPicker()
	}
	if i.form == nil {
		return nil
	}
	return i.form.Init()
}

// HandleBack consumes Esc for inspect-owned subphases handled inside this screen.
func (i *inspectScreen) HandleBack() (tea.Cmd, bool) {
	if i == nil {
		return nil, false
	}
	if i.phase == inspectPhaseRuntime {
		return nil, false
	}
	if i.phase != inspectPhaseKnownRepoPicker {
		return nil, false
	}
	if i.knownRepoPickerList.SettingFilter() || (i.knownRepoPickerList.FilterState() == list.FilterApplied && strings.TrimSpace(i.knownRepoPickerList.FilterValue()) != "") {
		updatedList, cmd := i.knownRepoPickerList.Update(tea.KeyMsg{Type: tea.KeyEsc})
		i.knownRepoPickerList = updatedList
		if choice := i.selectedKnownRepoPickerChoice(); strings.TrimSpace(choice) != "" {
			i.knownRepoPickerChoice = choice
		} else {
			i.knownRepoPickerChoice = ""
		}
		return cmd, true
	}
	i.phase = inspectPhaseSource
	i.buildForm()
	if i.form == nil {
		return nil, true
	}
	return i.form.Init(), true
}
