// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"sort"
	"strings"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"

	"github.com/evanmschultz/hylla/internal/core"
)

type inspectScreen struct {
	service              Service
	form                 *huh.Form
	width                int
	height               int
	source               string
	repoDir              string
	repoURL              string
	graphRef             string
	customAddr           string
	enrich               bool
	advanced             bool
	advancedIn           InspectAdvanced
	summaryModelChoice   string
	summaryModelCustom   string
	embeddingModelChoice string
	embeddingModelCustom string
	lastSummaryProvider  string
}

func newInspectScreen(service Service) screen {
	screen := &inspectScreen{service: service, source: "local"}
	screen.buildForm()
	return screen
}

func (i *inspectScreen) ID() screenID { return screenInspect }

func (i *inspectScreen) Init() tea.Cmd {
	if i.form == nil {
		return nil
	}
	return i.form.Init()
}

func (i *inspectScreen) SetSize(width, height int) {
	i.width = width
	i.height = height
	i.applyFormSize()
}

func (i *inspectScreen) Help() string {
	return renderHelpLine(i.width, keyUpDownMove, keyEnterSelect, keyEscBack, keyCtrlCQuit)
}

func (i *inspectScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	if i.form == nil {
		return i, nil
	}
	form, cmd := i.form.Update(msg)
	if updated, ok := form.(*huh.Form); ok {
		i.form = updated
	}
	if rebuild := i.maybeRebuildForProviderChange(); rebuild != nil {
		return i, rebuild
	}
	if i.form.State == huh.StateCompleted {
		plan, err := i.buildPlan()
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
		if err := i.validateEnrichAuth(plan); err != nil {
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
		if plan.RepoURL != "" {
			return i, tea.Batch(resetCmd, i.handleGitHubPlan(plan))
		}
		return i, tea.Batch(resetCmd, i.startInspect(plan))
	}
	return i, cmd
}

func (i *inspectScreen) View() string {
	if i.form == nil {
		return ""
	}
	return screenFrameStyle().Render(strings.TrimRight(i.form.View(), "\n"))
}

// applyFormSize constrains the inspect form to framed content dimensions.
func (i *inspectScreen) applyFormSize() {
	if i == nil || i.form == nil || i.width <= 0 || i.height <= 0 {
		return
	}
	i.form.WithWidth(screenFrameContentWidth(i.width))
	i.form.WithHeight(screenFrameContentHeight(i.height))
}

func (i *inspectScreen) buildForm() {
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
	summaryModels := modelsForProvider(config, summaryProviderRef)
	embeddingProviderRef := strings.TrimSpace(config.Embedding.ProviderRef)
	embeddingModels := modelsForProvider(config, embeddingProviderRef)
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
				Title("Repo source").
				Options(
					huh.NewOption("Local repo directory", "local"),
					huh.NewOption("GitHub repo URL", "github"),
				).
				Value(&i.source),
		).
			Title("Repo source").
			Description("Choose a local repo or GitHub URL. GitHub ingests will prompt for a version when needed."),
		huh.NewGroup(
			huh.NewInput().
				Title("Repo directory").
				Placeholder("/path/to/repo").
				Value(&i.repoDir),
		).
			Title("Local repo").
			Description("Path to the repository root on disk.").
			WithHideFunc(func() bool { return i.source != "local" }),
		huh.NewGroup(
			huh.NewInput().
				Title("GitHub repo URL").
				Placeholder("https://github.com/org/repo.git").
				Value(&i.repoURL),
		).
			Title("GitHub repo").
			Description("GitHub URLs only for now.").
			WithHideFunc(func() bool { return i.source != "github" }),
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
			huh.NewConfirm().
				Title("Run enrichment after ingest?").
				Affirmative("Yes, enrich").
				Negative("No, structural only").
				Value(&i.enrich),
		).
			Title("Enrichment").
			Description("Enrichment runs LLM summaries + embeddings after the structural ingest."),
		huh.NewGroup(
			huh.NewConfirm().
				Title("Configure advanced overrides?").
				Affirmative("Yes, set overrides").
				Negative("No, use config defaults").
				Value(&i.advanced),
		).
			Title("Advanced overrides").
			Description("Override repo metadata, refs, and model selections."),
		huh.NewGroup(
			huh.NewInput().Title("Repo ID override").Value(&i.advancedIn.RepoID),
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
	i.applyFormSize()
}

func (i *inspectScreen) buildPlan() (InspectPlan, error) {
	if i.advanced {
		i.applyAdvancedModelOverrides()
	}
	plan := InspectPlan{
		RepoDir:     strings.TrimSpace(i.repoDir),
		RepoURL:     strings.TrimSpace(i.repoURL),
		GraphRef:    strings.TrimSpace(i.graphRef),
		DgraphAddr:  strings.TrimSpace(i.customAddr),
		Enrich:      i.enrich,
		Advanced:    i.advancedIn,
		AdvancedSet: i.advanced,
	}
	if i.advanced {
		plan.Ref = strings.TrimSpace(i.advancedIn.Ref)
		plan.Version = strings.TrimSpace(i.advancedIn.Version)
		plan.RunID = strings.TrimSpace(i.advancedIn.RunID)
		if plan.Ref == "" && strings.TrimSpace(i.advancedIn.Commit) != "" {
			plan.Ref = strings.TrimSpace(i.advancedIn.Commit)
		}
	}
	if plan.RepoDir != "" && plan.RepoURL != "" {
		if i.source == "github" {
			plan.RepoDir = ""
		} else {
			plan.RepoURL = ""
		}
	}
	if i.source == "local" {
		plan.RepoURL = ""
		if plan.RepoDir == "" {
			return InspectPlan{}, fmt.Errorf("repo directory is required")
		}
	} else {
		plan.RepoDir = ""
		if plan.RepoURL == "" {
			return InspectPlan{}, fmt.Errorf("repo URL is required")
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
	return plan, nil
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

// validateEnrichAuth ensures required API keys are present for enrichment.
func (i *inspectScreen) validateEnrichAuth(plan InspectPlan) error {
	if !plan.Enrich {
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
	if summaryRef == "" {
		return fmt.Errorf("summary provider is not configured")
	}
	if embeddingRef == "" {
		return fmt.Errorf("embedding provider is not configured")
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

func (i *inspectScreen) handleGitHubPlan(plan InspectPlan) tea.Cmd {
	if i.service == nil {
		return nil
	}
	return pushScreenCmd(newWorkScreen(
		"Checking repo version",
		"Resolving tags and releases...",
		func() (tea.Cmd, error) {
			info, err := i.service.ResolveRepoVersion(context.Background(), plan.RepoURL, plan.RunID)
			if err != nil {
				return nil, err
			}
			plan.RunID = strings.TrimSpace(info.RunID)
			requestedRef, requestedIsVersion := requestedRefFromPlan(plan)
			if !info.Versioned && requestedRef != "" && !isLikelyGitHash(requestedRef) {
				return nil, fmt.Errorf("repo has no semver tags; use a commit hash ref")
			}
			if shouldPromptVersion(info, requestedRef, requestedIsVersion) {
				return replaceScreenCmd(newInspectVersionScreen(i.service, plan, info, requestedRef, requestedIsVersion)), nil
			}
			return i.startInspectCmd(plan, true)
		},
	))
}

func (i *inspectScreen) startInspect(plan InspectPlan) tea.Cmd {
	cmd, err := i.startInspectCmd(plan, false)
	if err != nil {
		return openModalCmd(newErrorModal(
			"Ingest failed",
			[]string{err.Error()},
			"inspect-error",
		))
	}
	return cmd
}

func (i *inspectScreen) startInspectCmd(plan InspectPlan, replace bool) (tea.Cmd, error) {
	instance, err := i.service.StartInspect(context.Background(), plan)
	if err != nil {
		return nil, err
	}
	if instance == nil {
		return nil, fmt.Errorf("inspect did not start")
	}
	selectCmd := selectWorkspaceProcessCmd("ingest", instance.ID)
	if replace {
		return selectCmd, nil
	}
	return selectCmd, nil
}

func requestedRefFromPlan(plan InspectPlan) (string, bool) {
	if ref := strings.TrimSpace(plan.Ref); ref != "" {
		return ref, false
	}
	if version := strings.TrimSpace(plan.Version); version != "" {
		return version, true
	}
	return "", false
}

func shouldPromptVersion(info RepoVersionOptions, requestedRef string, requestedIsVersion bool) bool {
	requestedRef = strings.TrimSpace(requestedRef)
	if !info.Versioned {
		return requestedRef == ""
	}
	if requestedRef == "" {
		return true
	}
	if !requestedIsVersion {
		return false
	}
	latestRelease := strings.TrimSpace(info.LatestRelease)
	return latestRelease != "" && latestRelease != requestedRef
}

// resetForm rebuilds the form to clear completion state while preserving values.
func (i *inspectScreen) resetForm() tea.Cmd {
	i.buildForm()
	if i.form == nil {
		return nil
	}
	return i.form.Init()
}
