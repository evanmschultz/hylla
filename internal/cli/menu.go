// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"

	"github.com/charmbracelet/huh"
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
	Source   inspectSourceKind    // Source describes the repo location.
	RepoDir  string               // RepoDir is the local repo path.
	RepoURL  string               // RepoURL is the GitHub repo URL.
	Enrich   bool                 // Enrich enables enrichment after ingest.
	Advanced inspectAdvancedInput // Advanced holds optional overrides.
	// AdvancedSet reports whether advanced overrides were explicitly configured.
	AdvancedSet bool
}

// inspectAdvancedInput captures optional inspect overrides.
type inspectAdvancedInput struct {
	RepoID          string // RepoID overrides module-based detection.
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
	Action  menuAction         // Action is the selected menu action.
	Inspect inspectMenuOptions // Inspect holds inspect inputs when selected.
	MCP     mcpOptions         // MCP holds MCP server options when selected.
}

// menuDefaults supplies default values for interactive prompts.
type menuDefaults struct {
	RepoDir string     // RepoDir is the default local repo directory.
	MCP     mcpOptions // MCP holds default MCP server settings.
}

// runInteractive collects interactive input and executes the chosen action.
func (r *Runner) runInteractive(ctx context.Context) error {
	defaults, err := defaultMenuDefaults()
	if err != nil {
		return err
	}
	plan, err := promptInteractivePlan(defaults)
	if err != nil {
		if errors.Is(err, huh.ErrUserAborted) {
			return nil
		}
		return err
	}
	return executeInteractivePlan(ctx, r, plan)
}

// promptInteractivePlan gathers interactive selections in a single multi-step form.
func promptInteractivePlan(defaults menuDefaults) (interactivePlan, error) {
	action := menuActionInspect
	source := inspectSourceLocal
	repoDir := strings.TrimSpace(defaults.RepoDir)
	repoURL := ""
	enrich := false
	advanced := false
	advancedOptions := defaultInspectAdvancedInput()
	mcpOptions := defaults.MCP

	form := huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[menuAction]().
				Title("What do you want to do?").
				Description(menuDescription(
					"Hylla ingests source repositories into a queryable graph, then serves that data via MCP.",
					[]string{
						"- Ingest a repo (inspect): build or refresh a repo snapshot in the graph.",
						"- Run MCP server: expose the graph over MCP for agents and tools.",
						"- Print LLM config: show the resolved provider/model settings.",
						"- Exit: quit without running anything.",
					},
					inspectAdvancedHint,
				)).
				Options(
					huh.NewOption("Ingest a repo (inspect)", menuActionInspect),
					huh.NewOption("Run MCP server", menuActionMCP),
					huh.NewOption("Print LLM config", menuActionLLMConfig),
					huh.NewOption("Exit", menuActionExit),
				).
				Value(&action),
		),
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
			huh.NewConfirm().
				Title("Run enrichment after ingest?").
				Description(menuDescription(
					"",
					[]string{"- Enrichment adds summaries + embeddings and requires provider API keys."},
					"",
				)).
				Affirmative("Yes, include enrichment").
				Negative("No, structural only").
				Value(&enrich),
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
				Value(&advancedOptions.RepoID),
			huh.NewInput().
				Title("Branch override (optional)").
				Value(&advancedOptions.Branch),
			huh.NewInput().
				Title("Commit override (optional)").
				Value(&advancedOptions.Commit),
		).Title("Advanced overrides (repo metadata)").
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
			WithHideFunc(func() bool { return action != menuActionInspect || !advanced || !enrich }),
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
	).WithShowHelp(true)

	if err := form.Run(); err != nil {
		return interactivePlan{}, err
	}
	return planFromSelections(action, source, repoDir, repoURL, enrich, advanced, advancedOptions, mcpOptions)
}

// planFromSelections normalizes form selections into an executable plan.
func planFromSelections(action menuAction, source inspectSourceKind, repoDir string, repoURL string, enrich bool, advanced bool, advancedOptions inspectAdvancedInput, mcpOptions mcpOptions) (interactivePlan, error) {
	switch action {
	case menuActionInspect:
		repoDir = strings.TrimSpace(repoDir)
		repoURL = strings.TrimSpace(repoURL)
		switch source {
		case inspectSourceLocal, inspectSourceGitHub:
		default:
			return interactivePlan{}, fmt.Errorf("unknown inspect source %q", source)
		}
		if source == inspectSourceLocal {
			if repoDir == "" {
				return interactivePlan{}, fmt.Errorf("repo directory is required")
			}
		}
		if source == inspectSourceGitHub {
			if repoURL == "" {
				return interactivePlan{}, fmt.Errorf("repo url is required")
			}
			if _, err := parseGitHubRepoURL(repoURL); err != nil {
				return interactivePlan{}, err
			}
		}
		advancedOptions = normalizeInspectAdvanced(advancedOptions)
		plan := inspectMenuOptions{
			Source:      source,
			RepoDir:     repoDir,
			RepoURL:     repoURL,
			Enrich:      enrich,
			Advanced:    advancedOptions,
			AdvancedSet: advanced,
		}
		return interactivePlan{Action: action, Inspect: plan}, nil
	case menuActionMCP:
		return interactivePlan{Action: action, MCP: mcpOptions}, nil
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
	var builder strings.Builder
	intro = strings.TrimSpace(intro)
	if intro != "" {
		builder.WriteString(intro)
	}
	if len(bullets) > 0 {
		if builder.Len() > 0 {
			builder.WriteString("\n\n")
		}
		builder.WriteString(strings.Join(bullets, "\n"))
	}
	hint = strings.TrimSpace(hint)
	if hint != "" {
		if builder.Len() > 0 {
			builder.WriteString("\n\n")
		}
		builder.WriteString(hint)
	}
	if builder.Len() == 0 {
		return ""
	}
	builder.WriteString("\n")
	return builder.String()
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
	// runLLMConfig prints the resolved LLM configuration.
	runLLMConfig(ctx context.Context) error
}

// defaultMenuDefaults builds defaults for interactive prompts.
func defaultMenuDefaults() (menuDefaults, error) {
	cwd, err := os.Getwd()
	if err != nil {
		return menuDefaults{}, fmt.Errorf("get cwd: %w", err)
	}
	mcpDefaults, err := parseMCPArgs(nil)
	if err != nil {
		return menuDefaults{}, err
	}
	return menuDefaults{RepoDir: cwd, MCP: mcpDefaults}, nil
}

// defaultInspectAdvancedInput returns the default advanced inspect overrides.
func defaultInspectAdvancedInput() inspectAdvancedInput {
	return inspectAdvancedInput{Interactive: true}
}

// buildInspectArgs converts menu selections into inspect CLI flags.
func buildInspectArgs(options inspectMenuOptions) []string {
	args := make([]string, 0, 16)
	if strings.TrimSpace(options.RepoDir) != "" {
		args = append(args, "--repo-dir", options.RepoDir)
	}
	if strings.TrimSpace(options.RepoURL) != "" {
		args = append(args, "--repo-url", options.RepoURL)
	}
	if options.Enrich {
		args = append(args, "--enrich")
	}
	adv := options.Advanced
	advancedActive := options.AdvancedSet || hasAdvancedStringOverrides(adv)
	if advancedActive && strings.TrimSpace(adv.RepoID) != "" {
		args = append(args, "--repo-id", adv.RepoID)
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
	return strings.TrimSpace(options.RepoID) != "" ||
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
	options.RepoID = strings.TrimSpace(options.RepoID)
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
	args := make([]string, 0, 6)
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
