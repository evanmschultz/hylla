// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"fmt"
	"os"
	"sort"
	"strconv"
	"strings"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"

	"github.com/evanmschultz/hylla/internal/cli/tui"
	"github.com/evanmschultz/hylla/internal/core"
)

// menuAction identifies the high-level CLI action selected in interactive mode.
type menuAction string

const (
	// interactiveCommandName is the hidden command that launches the menu.
	interactiveCommandName = "interactive"
	// inspectAdvancedHint is the advanced overrides hint for inspect flows.
	inspectAdvancedHint = "Advanced overrides are available as CLI flags. Run `hylla inspect --help` to use them."
	// menuActionInspect runs a repo ingest in interactive mode.
	menuActionInspect menuAction = "inspect"
	// menuActionMCP starts the MCP server.
	menuActionMCP menuAction = "mcp"
	// menuActionDgraphStart starts a Dgraph Docker container.
	menuActionDgraphStart menuAction = "dgraph-start"
	// menuActionStatus shows running instance status.
	menuActionStatus menuAction = "status"
	// menuActionLLMConfig prints the resolved LLM config.
	menuActionLLMConfig menuAction = "llm-config"
	// menuActionExit exits the interactive menu without action.
	menuActionExit menuAction = "exit"
)

// inspectSourceKind describes how the repo is selected in the menu.
type inspectSourceKind string

const (
	// inspectSourceLocal selects a local repository directory.
	inspectSourceLocal inspectSourceKind = "local"
	// inspectSourceGitHub selects a GitHub URL for cloning.
	inspectSourceGitHub inspectSourceKind = "github"
)

// inspectMenuOptions captures interactive selections for inspect.
type inspectMenuOptions struct {
	Source         inspectSourceKind    // Source describes the repo location.
	SourceDir      string               // SourceDir is the local repo path.
	SourceURL      string               // SourceURL is the GitHub repo URL.
	GraphRef       string               // GraphRef selects the Dgraph graph to ingest into.
	DgraphAddr     string               // DgraphAddr overrides the Dgraph gRPC address.
	EnrichmentMode string               // EnrichmentMode selects structural_only|embeddings_only|full_enrichment.
	Advanced       inspectAdvancedInput // Advanced holds optional overrides.
	// AdvancedSet reports whether advanced overrides were explicitly configured.
	AdvancedSet bool
}

// inspectAdvancedInput captures optional inspect overrides.
type inspectAdvancedInput struct {
	ArtifactID      string // ArtifactID overrides module-based detection.
	Branch          string // Branch overrides git branch detection.
	Commit          string // Commit overrides git commit detection.
	Ref             string // Ref selects a git ref (tag/branch/commit).
	Version         string // Version selects a semver tag.
	RunID           string // RunID overrides the inspect run ID.
	Interactive     bool   // Interactive enables version selection prompts.
	SummaryProvider string // SummaryProvider overrides summary provider selection.
	SummaryModel    string // SummaryModel overrides the summary model.
	EmbeddingModel  string // EmbeddingModel overrides the embedding model.
}

// interactivePlan records the menu selection and resulting options.
type interactivePlan struct {
	Action      menuAction         // Action is the selected menu action.
	Inspect     inspectMenuOptions // Inspect holds inspect inputs when selected.
	MCP         mcpOptions         // MCP holds MCP server options when selected.
	DgraphStart dgraphStartOptions // DgraphStart holds Dgraph startup options when selected.
}

// menuDefaults supplies default values for interactive prompts.
type menuDefaults struct {
	SourceDir    string              // SourceDir is the default local repo directory.
	MCP          mcpOptions          // MCP holds default MCP server settings.
	DgraphGraphs []dgraphGraphTarget // DgraphGraphs lists selectable Dgraph graph targets.
	MCPGraphs    []menuGraphOption   // MCPGraphs lists graph options for MCP selection.
	DefaultGraph string              // DefaultGraph is the configured MCP default graph.
}

// menuGraphOption describes a graph option in the interactive menu.
type menuGraphOption struct {
	Name  string // Name is the graph registry key.
	Label string // Label is the formatted display string.
}

// menuValidationError reports a user-correctable menu input issue.
type menuValidationError struct {
	title  string // title is the short error summary.
	detail string // detail is the human-readable explanation.
}

// Error returns the validation error message.
func (e *menuValidationError) Error() string {
	if e == nil {
		return ""
	}
	if strings.TrimSpace(e.detail) != "" {
		return e.detail
	}
	return e.title
}

// menuModel wraps a Huh form in a Bubble Tea model.
type menuModel struct {
	form    *huh.Form // form is the active interactive form.
	aborted bool      // aborted indicates whether the user aborted the menu.
}

// runMenuProgram executes a Bubble Tea program for the provided model.
var runMenuProgram = func(model tea.Model) (tea.Model, error) {
	program := tea.NewProgram(model)
	return program.Run()
}

// runInteractiveApp executes the interactive TUI application.
var runInteractiveApp = func(ctx context.Context, service tui.Service) error {
	app, err := tui.NewApp(ctx, service)
	if err != nil {
		return err
	}
	return app.Run()
}

// newMenuModel returns a Bubble Tea model for a Huh form.
func newMenuModel(form *huh.Form) *menuModel {
	return &menuModel{form: form}
}

// Init initializes the Bubble Tea model.
func (m *menuModel) Init() tea.Cmd {
	if m == nil || m.form == nil {
		return nil
	}
	return m.form.Init()
}

// Update handles Bubble Tea messages and updates the form state.
func (m *menuModel) Update(msg tea.Msg) (tea.Model, tea.Cmd) {
	if m == nil || m.form == nil {
		return m, nil
	}
	switch msg := msg.(type) {
	case tea.KeyMsg:
		switch msg.String() {
		case "ctrl+c":
			m.aborted = true
			return m, tea.Quit
		}
	}

	form, cmd := m.form.Update(msg)
	if updated, ok := form.(*huh.Form); ok {
		m.form = updated
	}
	if m.form.State == huh.StateCompleted {
		return m, tea.Quit
	}
	return m, cmd
}

// View renders the Bubble Tea view for the menu.
func (m *menuModel) View() string {
	if m == nil || m.form == nil {
		return ""
	}
	view := strings.TrimRight(m.form.View(), "\n")
	help := m.form.Help().ShortHelpView(m.form.KeyBinds())
	if help == "" {
		return view
	}
	if view == "" {
		return help
	}
	return view + "\n\n" + help
}

// runInteractive collects interactive input and executes the chosen action.
func (r *Runner) runInteractive(ctx context.Context) error {
	if r != nil && r.logger != nil {
		r.logger.Info("interactive tui starting")
	}
	err := runInteractiveApp(ctx, newTUIService(r))
	if r != nil && r.logger != nil {
		if err != nil {
			r.logger.Error("interactive tui failed", "err", err)
		} else {
			r.logger.Info("interactive tui stopped")
		}
	}
	return err
}

// promptInteractivePlan gathers interactive selections in a single multi-step form.
func promptInteractivePlan(defaults menuDefaults) (interactivePlan, error) {
	action := menuActionInspect
	source := inspectSourceLocal
	repoDir := strings.TrimSpace(defaults.SourceDir)
	repoURL := ""
	inspectGraphChoice := defaultInspectGraphChoice(defaults)
	dgraphAddr := ""
	enrichmentMode := core.EnrichmentModeEmbeddingsOnly
	advanced := false
	advancedOptions := defaultInspectAdvancedInput()
	mcpOptions := defaults.MCP
	if strings.TrimSpace(mcpOptions.DefaultGraph) == "" {
		mcpOptions.DefaultGraph = defaults.DefaultGraph
	}
	startDgraphName := ""
	startDgraphGRPCPort := ""
	startDgraphHTTPPort := ""
	startDgraphImage := ""
	startDgraphVolume := ""

	inspectGraphOptions := buildDgraphMenuOptions(defaults.DgraphGraphs)
	mcpGraphOptions := buildGraphMenuOptions(defaults.MCPGraphs)

	form := huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[menuAction]().
				Title("What do you want to do?").
				Description(menuDescription(
					"Hylla ingests source repositories into a queryable graph, then serves that data via MCP.",
					[]string{
						"- Ingest a repo (inspect): build or refresh a repo snapshot in the graph.",
						"- Run MCP server: expose the graph over MCP for agents and tools.",
						"- Start Dgraph (Docker): launch a local Dgraph container for ingest + MCP.",
						"- View running instances: check MCP + Dgraph status.",
						"- Print LLM config: show the resolved provider/model settings.",
						"- Exit: quit without running anything.",
					},
					inspectAdvancedHint,
				)).
				Options(
					huh.NewOption("Ingest a repo (inspect)", menuActionInspect),
					huh.NewOption("Run MCP server", menuActionMCP),
					huh.NewOption("Start Dgraph (Docker)", menuActionDgraphStart),
					huh.NewOption("View running instances", menuActionStatus),
					huh.NewOption("Print LLM config", menuActionLLMConfig),
					huh.NewOption("Exit", menuActionExit),
				).
				Value(&action),
		),
		huh.NewGroup(
			huh.NewInput().
				Title("Dgraph container name (optional)").
				Placeholder(defaultDgraphName).
				Value(&startDgraphName),
			huh.NewInput().
				Title("Dgraph gRPC port (optional)").
				Placeholder(fmt.Sprintf("%d", defaultDgraphGRPCPort)).
				Value(&startDgraphGRPCPort),
			huh.NewInput().
				Title("Dgraph HTTP port (optional)").
				Placeholder(fmt.Sprintf("%d", defaultDgraphHTTPPort)).
				Value(&startDgraphHTTPPort),
			huh.NewInput().
				Title("Dgraph image (optional)").
				Placeholder(defaultDgraphImage).
				Value(&startDgraphImage),
			huh.NewInput().
				Title("Dgraph volume (optional)").
				Placeholder(defaultDgraphVolume(defaultDgraphName)).
				Value(&startDgraphVolume),
		).Title("Start Dgraph (Docker)").
			Description(menuDescription(
				"",
				[]string{
					"- Starts or reuses a local Dgraph Docker container.",
					fmt.Sprintf("- Default name: %s", defaultDgraphName),
					fmt.Sprintf("- Default gRPC port: %d", defaultDgraphGRPCPort),
					fmt.Sprintf("- Default HTTP port: %d", defaultDgraphHTTPPort),
					fmt.Sprintf("- Default image: %s", defaultDgraphImage),
					"- Default volume: hylla-dgraph-data (or hylla-dgraph-data-<name>).",
				},
				"",
			)).
			WithHideFunc(func() bool { return action != menuActionDgraphStart }),
		huh.NewGroup(
			huh.NewSelect[inspectSourceKind]().
				Title("Select repo source").
				Description(menuDescription(
					"",
					[]string{
						"- Local repo uses a checked-out directory on disk.",
						"- GitHub URL clones the repo into the Hylla temp cache for this run.",
					},
					"",
				)).
				Options(
					huh.NewOption("Local repo directory", inspectSourceLocal),
					huh.NewOption("GitHub repo URL", inspectSourceGitHub),
				).
				Value(&source),
		).WithHideFunc(func() bool { return action != menuActionInspect }),
		huh.NewGroup(
			huh.NewInput().
				Title("Local repo directory").
				Description(menuDescription(
					"",
					[]string{"- Path to the repo root (must contain go.mod, go.work, or .git)."},
					"",
				)).
				Value(&repoDir),
		).WithHideFunc(func() bool { return action != menuActionInspect || source != inspectSourceLocal }),
		huh.NewGroup(
			huh.NewInput().
				Title("GitHub repo URL").
				Description(menuDescription(
					"",
					[]string{
						"- GitHub-only for now.",
						"- The repo will be cloned into the Hylla temp cache for this run.",
					},
					"",
				)).
				Placeholder("https://github.com/org/repo.git").
				Value(&repoURL),
		).WithHideFunc(func() bool { return action != menuActionInspect || source != inspectSourceGitHub }),
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Select Dgraph graph").
				Description(menuDescription(
					"",
					[]string{
						"- Choose the Dgraph graph that will receive this ingest.",
						"- Graphs are defined in config under [graphs].",
					},
					"",
				)).
				Options(inspectGraphOptions...).
				Value(&inspectGraphChoice),
		).WithHideFunc(func() bool { return action != menuActionInspect }),
		huh.NewGroup(
			huh.NewInput().
				Title("Dgraph gRPC address").
				Description(menuDescription(
					"",
					[]string{"- Example: localhost:9080"},
					"",
				)).
				Value(&dgraphAddr),
		).WithHideFunc(func() bool { return action != menuActionInspect || inspectGraphChoice != "custom" }),
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Enrichment mode").
				Description(menuDescription(
					"",
					[]string{
						"- Structural only stores graph structure without LLM output.",
						"- Embeddings only stores embeddings without summaries.",
						"- Full enrichment stores summaries plus embeddings.",
					},
					"",
				)).
				Options(
					huh.NewOption("Embeddings only", core.EnrichmentModeEmbeddingsOnly),
					huh.NewOption("Full enrichment", core.EnrichmentModeFull),
					huh.NewOption("Structural only", core.EnrichmentModeStructuralOnly),
				).
				Value(&enrichmentMode),
		).WithHideFunc(func() bool { return action != menuActionInspect }),
		huh.NewGroup(
			huh.NewConfirm().
				Title("Configure advanced overrides?").
				Description(menuDescription(
					"",
					[]string{
						"- Overrides apply on top of config values.",
						"- Choosing \"No\" uses config defaults and inferred repo data.",
					},
					"",
				)).
				Affirmative("Yes, set overrides").
				Negative("No, use config defaults").
				Value(&advanced),
		).WithHideFunc(func() bool { return action != menuActionInspect }),
		huh.NewGroup(
			huh.NewInput().
				Title("Repo ID override (optional)").
				Value(&advancedOptions.ArtifactID),
			huh.NewInput().
				Title("Branch override (optional)").
				Value(&advancedOptions.Branch),
			huh.NewInput().
				Title("Commit override (optional)").
				Value(&advancedOptions.Commit),
		).Title("Advanced overrides (artifact metadata)").
			Description(menuDescription(
				"",
				[]string{
					"- Override repo identity and git metadata recorded in the graph.",
					"- Leave blank to use config defaults and inferred repo data.",
				},
				"",
			)).
			WithHideFunc(func() bool { return action != menuActionInspect || !advanced }),
		huh.NewGroup(
			huh.NewInput().
				Title("Git ref override (optional)").
				Value(&advancedOptions.Ref),
			huh.NewInput().
				Title("Version override (optional)").
				Value(&advancedOptions.Version),
			huh.NewInput().
				Title("Run ID override (optional)").
				Value(&advancedOptions.RunID),
		).Title("Advanced overrides (ref + run)").
			Description(menuDescription(
				"",
				[]string{
					"- Override the ref/version/run metadata for the ingest.",
					"- Git ref/version apply only to GitHub URL ingests.",
				},
				"",
			)).
			WithHideFunc(func() bool { return action != menuActionInspect || !advanced }),
		huh.NewGroup(
			huh.NewConfirm().
				Title("Prompt for version selection when missing?").
				Description(menuDescription(
					"",
					[]string{"- If enabled, Hylla will ask for a tag/branch/commit when none is provided."},
					"",
				)).
				Affirmative("Yes, prompt for version").
				Negative("No, choose defaults automatically").
				Value(&advancedOptions.Interactive),
		).WithHideFunc(func() bool { return action != menuActionInspect || !advanced }),
		huh.NewGroup(
			huh.NewInput().
				Title("Summary provider override (optional)").
				Value(&advancedOptions.SummaryProvider),
			huh.NewInput().
				Title("Summary model override (optional)").
				Value(&advancedOptions.SummaryModel),
			huh.NewInput().
				Title("Embedding model override (optional)").
				Value(&advancedOptions.EmbeddingModel),
		).Title("Advanced overrides (enrichment)").
			Description(menuDescription(
				"",
				[]string{
					"- Override summary and embedding provider/model selections.",
					"- Leave blank to use config defaults.",
				},
				"",
			)).
			WithHideFunc(func() bool {
				return action != menuActionInspect || !advanced || strings.TrimSpace(enrichmentMode) == core.EnrichmentModeStructuralOnly
			}),
		huh.NewGroup(
			huh.NewMultiSelect[string]().
				Title("Select graphs to serve").
				Description(menuDescription(
					"",
					[]string{
						"- Leave empty to serve all configured graphs.",
						"- Dgraph graphs require a reachable Dgraph instance.",
						"- To start a new Dgraph container, return to the main menu.",
					},
					"",
				)).
				Options(mcpGraphOptions...).
				Value(&mcpOptions.GraphRefs),
		).WithHideFunc(func() bool { return action != menuActionMCP }),
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Default graph for MCP").
				Description(menuDescription(
					"",
					[]string{"- Used when graph_ref is omitted in MCP calls."},
					"",
				)).
				Options(mcpGraphOptions...).
				Value(&mcpOptions.DefaultGraph),
		).WithHideFunc(func() bool { return action != menuActionMCP }),
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("MCP transport").
				Options(mcpTransportOptions(mcpOptions.Transport)...).
				Value(&mcpOptions.Transport),
			huh.NewInput().
				Title("Listen address").
				Value(&mcpOptions.ListenAddr),
			huh.NewInput().
				Title("Endpoint path").
				Value(&mcpOptions.EndpointPath),
		).Title("MCP server options").
			Description(menuDescription(
				"",
				[]string{
					"- Streamable HTTP is the supported transport for Hylla MCP.",
					"- Configure the listen address and endpoint path.",
				},
				"",
			)).
			WithHideFunc(func() bool { return action != menuActionMCP }),
	).WithShowHelp(false)

	model := newMenuModel(form)
	finalModel, err := runMenuProgram(model)
	if err != nil {
		if errors.Is(err, tea.ErrInterrupted) {
			return interactivePlan{}, huh.ErrUserAborted
		}
		return interactivePlan{}, err
	}
	finalMenu, ok := finalModel.(*menuModel)
	if !ok {
		return interactivePlan{}, fmt.Errorf("interactive menu returned unexpected model")
	}
	if finalMenu.aborted || finalMenu.form.State != huh.StateCompleted {
		return interactivePlan{}, huh.ErrUserAborted
	}
	var parseErr error
	graphRef := strings.TrimSpace(inspectGraphChoice)
	addrOverride := strings.TrimSpace(dgraphAddr)
	if graphRef == "custom" {
		graphRef = ""
	} else {
		addrOverride = ""
	}
	var startOptions dgraphStartOptions
	if action == menuActionDgraphStart {
		startOptions = dgraphStartOptions{
			Enabled: true,
			Name:    startDgraphName,
			Image:   startDgraphImage,
			Volume:  startDgraphVolume,
		}
		startOptions.GRPCPort, parseErr = parseOptionalPort(startDgraphGRPCPort)
		if parseErr != nil {
			return interactivePlan{}, parseErr
		}
		startOptions.HTTPPort, parseErr = parseOptionalPort(startDgraphHTTPPort)
		if parseErr != nil {
			return interactivePlan{}, parseErr
		}
	}
	return planFromSelections(action, source, repoDir, repoURL, graphRef, addrOverride, enrichmentMode, advanced, startOptions, advancedOptions, mcpOptions)
}

// planFromSelections normalizes form selections into an executable plan.
func planFromSelections(action menuAction, source inspectSourceKind, repoDir string, repoURL string, graphRef string, dgraphAddr string, enrichmentMode string, advanced bool, dgraphStart dgraphStartOptions, advancedOptions inspectAdvancedInput, mcpOptions mcpOptions) (interactivePlan, error) {
	switch action {
	case menuActionInspect:
		repoDir = strings.TrimSpace(repoDir)
		repoURL = strings.TrimSpace(repoURL)
		graphRef = strings.TrimSpace(graphRef)
		dgraphAddr = strings.TrimSpace(dgraphAddr)
		switch source {
		case inspectSourceLocal, inspectSourceGitHub:
		default:
			return interactivePlan{}, fmt.Errorf("unknown inspect source %q", source)
		}
		if source == inspectSourceLocal {
			repoURL = ""
			if repoDir == "" {
				return interactivePlan{}, &menuValidationError{
					title:  "Repo directory required",
					detail: "Local repo directory is required",
				}
			}
		}
		if source == inspectSourceGitHub {
			repoDir = ""
			if repoURL == "" {
				return interactivePlan{}, &menuValidationError{
					title:  "Repo URL required",
					detail: "GitHub repo URL is required",
				}
			}
			if _, err := parseGitHubRepoURL(repoURL); err != nil {
				return interactivePlan{}, &menuValidationError{
					title:  "Invalid GitHub URL",
					detail: err.Error(),
				}
			}
		}
		if graphRef != "" && dgraphAddr != "" {
			return interactivePlan{}, &menuValidationError{
				title:  "Graph selection conflict",
				detail: "Choose either graph selection or dgraph address override, not both",
			}
		}
		switch strings.TrimSpace(enrichmentMode) {
		case core.EnrichmentModeStructuralOnly, core.EnrichmentModeEmbeddingsOnly, core.EnrichmentModeFull:
		default:
			return interactivePlan{}, fmt.Errorf("unknown enrichment mode %q", enrichmentMode)
		}
		advancedOptions = normalizeInspectAdvanced(advancedOptions)
		plan := inspectMenuOptions{
			Source:         source,
			SourceDir:      repoDir,
			SourceURL:      repoURL,
			GraphRef:       graphRef,
			DgraphAddr:     dgraphAddr,
			EnrichmentMode: strings.TrimSpace(enrichmentMode),
			Advanced:       advancedOptions,
			AdvancedSet:    advanced,
		}
		return interactivePlan{Action: action, Inspect: plan}, nil
	case menuActionMCP:
		return interactivePlan{Action: action, MCP: mcpOptions}, nil
	case menuActionDgraphStart:
		if !dgraphStart.Enabled {
			dgraphStart.Enabled = true
		}
		return interactivePlan{Action: action, DgraphStart: dgraphStart}, nil
	case menuActionStatus:
		return interactivePlan{Action: action}, nil
	case menuActionLLMConfig:
		return interactivePlan{Action: action}, nil
	case menuActionExit:
		return interactivePlan{Action: action}, nil
	default:
		return interactivePlan{}, fmt.Errorf("unknown menu action %q", action)
	}
}

// menuDescription formats menu descriptions with bullets and a hint line.
func menuDescription(intro string, bullets []string, hint string) string {
	var sections []string
	intro = strings.TrimSpace(intro)
	if intro != "" {
		sections = append(sections, intro)
	}
	if len(bullets) > 0 {
		sections = append(sections, strings.Join(bullets, "\n"))
	}
	hint = strings.TrimSpace(hint)
	if hint != "" {
		sections = append(sections, hint)
	}
	if len(sections) == 0 {
		return ""
	}
	return strings.Join(sections, "\n\n")
}

// handleInteractiveError decides whether an interactive error should be handled in-menu.
func handleInteractiveError(err error) (bool, error) {
	var unavailable *dgraphUnavailableError
	if errors.As(err, &unavailable) {
		return true, promptDgraphUnavailableFn(unavailable)
	}
	var portErr *portInUseError
	if errors.As(err, &portErr) {
		return true, promptPortInUseFn(portErr)
	}
	var validation *menuValidationError
	if errors.As(err, &validation) {
		return true, promptMenuValidationFn(validation)
	}
	return false, nil
}

// promptDgraphUnavailableFn allows tests to stub the Dgraph error prompt.
var (
	promptDgraphUnavailableFn = promptDgraphUnavailable
	// promptPortInUseFn allows tests to stub the port error prompt.
	promptPortInUseFn = promptPortInUse
	// promptMenuValidationFn allows tests to stub menu validation prompts.
	promptMenuValidationFn = promptMenuValidation
)

// promptDgraphUnavailable displays a menu error for unreachable Dgraph.
func promptDgraphUnavailable(unavailable *dgraphUnavailableError) error {
	if unavailable == nil {
		return nil
	}
	description := menuDescription(
		"",
		[]string{
			fmt.Sprintf("- Dgraph is not reachable at %s.", unavailable.addr),
			"- Return to the main menu to start Dgraph.",
		},
		"",
	)
	backToMenu := false
	form := huh.NewForm(
		huh.NewGroup(
			huh.NewConfirm().
				Title("Dgraph is not reachable").
				Description(description).
				Affirmative("Back to main menu").
				Negative("Exit").
				Value(&backToMenu),
		),
	).WithShowHelp(false).WithShowErrors(false)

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
	if finalMenu.aborted || !backToMenu {
		return huh.ErrUserAborted
	}
	return nil
}

// promptPortInUse displays a menu error for port conflicts.
func promptPortInUse(portErr *portInUseError) error {
	if portErr == nil {
		return nil
	}
	description := menuDescription(
		"",
		[]string{
			fmt.Sprintf("- %s.", portErr.Error()),
			"- Choose a different port and try again.",
		},
		"",
	)
	backToMenu := false
	form := huh.NewForm(
		huh.NewGroup(
			huh.NewConfirm().
				Title("Port conflict").
				Description(description).
				Affirmative("Back to main menu").
				Negative("Exit").
				Value(&backToMenu),
		),
	).WithShowHelp(false).WithShowErrors(false)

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
	if finalMenu.aborted || !backToMenu {
		return huh.ErrUserAborted
	}
	return nil
}

// promptMenuValidation displays a menu error for invalid menu inputs.
func promptMenuValidation(validation *menuValidationError) error {
	if validation == nil {
		return nil
	}
	title := strings.TrimSpace(validation.title)
	if title == "" {
		title = "Menu input error"
	}
	detail := strings.TrimSpace(validation.Error())
	description := menuDescription(
		"",
		[]string{
			fmt.Sprintf("- %s.", strings.TrimSuffix(detail, ".")),
			"- Return to the main menu to update your selection.",
		},
		"",
	)
	backToMenu := false
	form := huh.NewForm(
		huh.NewGroup(
			huh.NewConfirm().
				Title(title).
				Description(description).
				Affirmative("Back to main menu").
				Negative("Exit").
				Value(&backToMenu),
		),
	).WithShowHelp(false).WithShowErrors(false)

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
	if finalMenu.aborted || !backToMenu {
		return huh.ErrUserAborted
	}
	return nil
}

// executeInteractivePlan runs the selected action for an interactive plan.
func executeInteractivePlan(ctx context.Context, executor menuExecutor, plan interactivePlan) error {
	switch plan.Action {
	case menuActionInspect:
		args := buildInspectArgs(plan.Inspect)
		return executor.runInspect(ctx, args)
	case menuActionMCP:
		args := buildMCPArgs(plan.MCP)
		return executor.runMCP(ctx, args)
	case menuActionDgraphStart:
		return executor.runDgraphStart(ctx, plan.DgraphStart)
	case menuActionStatus:
		return executor.runStatusView(ctx)
	case menuActionLLMConfig:
		return executor.runLLMConfig(ctx)
	case menuActionExit:
		return nil
	default:
		return fmt.Errorf("unknown menu action %q", plan.Action)
	}
}

// menuExecutor abstracts the actions executed from the interactive menu.
type menuExecutor interface {
	// runInspect executes the inspect flow with CLI args.
	runInspect(ctx context.Context, args []string) error
	// runMCP executes the MCP server flow with CLI args.
	runMCP(ctx context.Context, args []string) error
	// runDgraphStart starts a local Dgraph Docker container.
	runDgraphStart(ctx context.Context, options dgraphStartOptions) error
	// runStatusView shows running instance status.
	runStatusView(ctx context.Context) error
	// runLLMConfig prints the resolved LLM configuration.
	runLLMConfig(ctx context.Context) error
}

// defaultMenuDefaults builds defaults for interactive prompts.
func defaultMenuDefaults(config core.Config) (menuDefaults, error) {
	cwd, err := os.Getwd()
	if err != nil {
		return menuDefaults{}, fmt.Errorf("get cwd: %w", err)
	}
	mcpDefaults, err := parseMCPArgs(nil)
	if err != nil {
		return menuDefaults{}, err
	}
	mcpDefaults.DefaultGraph = strings.TrimSpace(config.MCP.DefaultGraph)
	dgraphTargets, err := allDgraphGraphTargets(config)
	if err != nil {
		return menuDefaults{}, err
	}
	return menuDefaults{
		SourceDir:    cwd,
		MCP:          mcpDefaults,
		DgraphGraphs: dgraphTargets,
		MCPGraphs:    buildMenuGraphOptions(config),
		DefaultGraph: strings.TrimSpace(config.MCP.DefaultGraph),
	}, nil
}

// buildMenuGraphOptions formats graph entries for the interactive menu.
func buildMenuGraphOptions(config core.Config) []menuGraphOption {
	options := map[string]menuGraphOption{}
	addOption := func(name string, label string) {
		name = strings.TrimSpace(name)
		if name == "" {
			return
		}
		if _, ok := options[name]; ok {
			return
		}
		options[name] = menuGraphOption{Name: name, Label: label}
	}

	localGraph, hasLocal := config.Graphs["local"]
	if !hasLocal || graphBackend(localGraph) != "dgraph" {
		if addr := strings.TrimSpace(config.Dgraph.Addr); addr != "" {
			addOption("local", fmt.Sprintf("local (dgraph %s)", addr))
		}
	}

	for name, graph := range config.Graphs {
		if graphBackend(graph) != "dgraph" {
			// TODO: expose non-dgraph graph targets in the interactive menu once remote backends are supported.
			continue
		}
		addr := strings.TrimSpace(graph.Addr)
		if addr == "" {
			addr = strings.TrimSpace(config.Dgraph.Addr)
		}
		label := fmt.Sprintf("%s (dgraph)", name)
		if addr != "" {
			label = fmt.Sprintf("%s (dgraph %s)", name, addr)
		}
		addOption(name, label)
	}

	sorted := make([]menuGraphOption, 0, len(options))
	for _, option := range options {
		sorted = append(sorted, option)
	}
	sort.Slice(sorted, func(i, j int) bool {
		return sorted[i].Name < sorted[j].Name
	})
	return sorted
}

// defaultInspectGraphChoice selects the default graph option for inspect.
func defaultInspectGraphChoice(defaults menuDefaults) string {
	for _, target := range defaults.DgraphGraphs {
		if strings.TrimSpace(target.Name) != "" {
			return target.Name
		}
	}
	return "custom"
}

// buildDgraphMenuOptions builds select options for Dgraph graphs.
func buildDgraphMenuOptions(targets []dgraphGraphTarget) []huh.Option[string] {
	options := make([]huh.Option[string], 0, len(targets)+1)
	for _, target := range targets {
		label := target.Name
		if strings.TrimSpace(target.Addr) != "" {
			label = fmt.Sprintf("%s (dgraph %s)", target.Name, target.Addr)
		} else if label != "" {
			label = fmt.Sprintf("%s (dgraph)", target.Name)
		}
		options = append(options, huh.NewOption(label, target.Name))
	}
	options = append(options, huh.NewOption("Custom address", "custom"))
	return options
}

// buildGraphMenuOptions builds select options for MCP graph selection.
func buildGraphMenuOptions(graphs []menuGraphOption) []huh.Option[string] {
	options := make([]huh.Option[string], 0, len(graphs))
	for _, graph := range graphs {
		label := strings.TrimSpace(graph.Label)
		if label == "" {
			label = graph.Name
		}
		options = append(options, huh.NewOption(label, graph.Name))
	}
	return options
}

// parseOptionalPort parses a numeric port override from a string.
func parseOptionalPort(value string) (int, error) {
	value = strings.TrimSpace(value)
	if value == "" {
		return 0, nil
	}
	port, err := strconv.Atoi(value)
	if err != nil || port <= 0 {
		return 0, fmt.Errorf("invalid port %q", value)
	}
	return port, nil
}

// defaultInspectAdvancedInput returns the default advanced inspect overrides.
func defaultInspectAdvancedInput() inspectAdvancedInput {
	return inspectAdvancedInput{Interactive: true}
}

// buildInspectArgs converts menu selections into inspect CLI flags.
func buildInspectArgs(options inspectMenuOptions) []string {
	args := make([]string, 0, 24)
	if options.Source == inspectSourceLocal && strings.TrimSpace(options.SourceDir) != "" {
		args = append(args, "--source-dir", options.SourceDir)
	}
	if options.Source == inspectSourceGitHub && strings.TrimSpace(options.SourceURL) != "" {
		args = append(args, "--source-url", options.SourceURL)
	}
	if strings.TrimSpace(options.GraphRef) != "" {
		args = append(args, "--graph", options.GraphRef)
	}
	if strings.TrimSpace(options.DgraphAddr) != "" {
		args = append(args, "--dgraph-addr", options.DgraphAddr)
	}
	if strings.TrimSpace(options.EnrichmentMode) != "" {
		args = append(args, "--enrichment-mode", strings.TrimSpace(options.EnrichmentMode))
	}
	adv := options.Advanced
	advancedActive := options.AdvancedSet || hasAdvancedStringOverrides(adv)
	if advancedActive && strings.TrimSpace(adv.ArtifactID) != "" {
		args = append(args, "--artifact-id", adv.ArtifactID)
	}
	if advancedActive && strings.TrimSpace(adv.Branch) != "" {
		args = append(args, "--branch", adv.Branch)
	}
	if advancedActive && strings.TrimSpace(adv.Commit) != "" {
		args = append(args, "--commit", adv.Commit)
	}
	if advancedActive && strings.TrimSpace(adv.Ref) != "" {
		args = append(args, "--ref", adv.Ref)
	}
	if advancedActive && strings.TrimSpace(adv.Version) != "" {
		args = append(args, "--version", adv.Version)
	}
	if advancedActive && strings.TrimSpace(adv.RunID) != "" {
		args = append(args, "--run-id", adv.RunID)
	}
	if options.AdvancedSet && !adv.Interactive {
		args = append(args, "--interactive=false")
	}
	if advancedActive && strings.TrimSpace(adv.SummaryProvider) != "" {
		args = append(args, "--summary-provider", adv.SummaryProvider)
	}
	if advancedActive && strings.TrimSpace(adv.SummaryModel) != "" {
		args = append(args, "--summary-model", adv.SummaryModel)
	}
	if advancedActive && strings.TrimSpace(adv.EmbeddingModel) != "" {
		args = append(args, "--embedding-model", adv.EmbeddingModel)
	}
	return args
}

// hasAdvancedStringOverrides reports whether string overrides are set.
func hasAdvancedStringOverrides(options inspectAdvancedInput) bool {
	return strings.TrimSpace(options.ArtifactID) != "" ||
		strings.TrimSpace(options.Branch) != "" ||
		strings.TrimSpace(options.Commit) != "" ||
		strings.TrimSpace(options.Ref) != "" ||
		strings.TrimSpace(options.Version) != "" ||
		strings.TrimSpace(options.RunID) != "" ||
		strings.TrimSpace(options.SummaryProvider) != "" ||
		strings.TrimSpace(options.SummaryModel) != "" ||
		strings.TrimSpace(options.EmbeddingModel) != ""
}

// normalizeInspectAdvanced trims string inputs for advanced overrides.
func normalizeInspectAdvanced(options inspectAdvancedInput) inspectAdvancedInput {
	options.ArtifactID = strings.TrimSpace(options.ArtifactID)
	options.Branch = strings.TrimSpace(options.Branch)
	options.Commit = strings.TrimSpace(options.Commit)
	options.Ref = strings.TrimSpace(options.Ref)
	options.Version = strings.TrimSpace(options.Version)
	options.RunID = strings.TrimSpace(options.RunID)
	options.SummaryProvider = strings.TrimSpace(options.SummaryProvider)
	options.SummaryModel = strings.TrimSpace(options.SummaryModel)
	options.EmbeddingModel = strings.TrimSpace(options.EmbeddingModel)
	return options
}

// buildMCPArgs converts interactive MCP options into CLI flags.
func buildMCPArgs(options mcpOptions) []string {
	args := make([]string, 0, 12)
	transport := strings.TrimSpace(options.Transport)
	if transport != "" {
		args = append(args, "--transport", transport)
	}
	listen := strings.TrimSpace(options.ListenAddr)
	if listen != "" {
		args = append(args, "--listen", listen)
	}
	endpoint := strings.TrimSpace(options.EndpointPath)
	if endpoint != "" {
		args = append(args, "--endpoint", endpoint)
	}
	if strings.TrimSpace(options.DefaultGraph) != "" {
		args = append(args, "--default-graph", options.DefaultGraph)
	}
	for _, ref := range options.GraphRefs {
		ref = strings.TrimSpace(ref)
		if ref == "" {
			continue
		}
		args = append(args, "--graph", ref)
	}
	if options.DgraphStart.Enabled {
		args = append(args, "--dgraph-start")
	}
	if options.DgraphStart.Enabled && strings.TrimSpace(options.DgraphStart.Name) != "" {
		args = append(args, "--dgraph-name", options.DgraphStart.Name)
	}
	if options.DgraphStart.Enabled && options.DgraphStart.GRPCPort != 0 {
		args = append(args, "--dgraph-grpc-port", fmt.Sprintf("%d", options.DgraphStart.GRPCPort))
	}
	if options.DgraphStart.Enabled && options.DgraphStart.HTTPPort != 0 {
		args = append(args, "--dgraph-http-port", fmt.Sprintf("%d", options.DgraphStart.HTTPPort))
	}
	if options.DgraphStart.Enabled && strings.TrimSpace(options.DgraphStart.Image) != "" {
		args = append(args, "--dgraph-image", options.DgraphStart.Image)
	}
	if options.DgraphStart.Enabled && strings.TrimSpace(options.DgraphStart.Volume) != "" {
		args = append(args, "--dgraph-volume", options.DgraphStart.Volume)
	}
	return args
}

// mcpTransportOptions returns menu options for the MCP transport.
func mcpTransportOptions(defaultTransport string) []huh.Option[string] {
	options := []huh.Option[string]{
		huh.NewOption("Streamable HTTP", "streamablehttp"),
	}
	defaultTransport = strings.TrimSpace(defaultTransport)
	if defaultTransport != "" && defaultTransport != "streamablehttp" {
		options = append(options, huh.NewOption(fmt.Sprintf("Custom (%s)", defaultTransport), defaultTransport))
	}
	return options
}
