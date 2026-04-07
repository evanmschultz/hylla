// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"strings"
	"testing"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"

	"github.com/evanmschultz/hylla/internal/core"
)

// stubMenuExecutor captures menu execution requests.
type stubMenuExecutor struct {
	inspectArgs []string
	mcpArgs     []string
	dgraphCalls int
	statusCalls int
	llmCalls    int
	err         error
}

// runInspect records inspect args.
func (s *stubMenuExecutor) runInspect(_ context.Context, args []string) error {
	s.inspectArgs = append([]string{}, args...)
	return s.err
}

// runMCP records MCP args.
func (s *stubMenuExecutor) runMCP(_ context.Context, args []string) error {
	s.mcpArgs = append([]string{}, args...)
	return s.err
}

// runDgraphStart records Dgraph start calls.
func (s *stubMenuExecutor) runDgraphStart(_ context.Context, _ dgraphStartOptions) error {
	s.dgraphCalls++
	return s.err
}

// runStatusView records status view calls.
func (s *stubMenuExecutor) runStatusView(_ context.Context) error {
	s.statusCalls++
	return s.err
}

// runLLMConfig records LLM config calls.
func (s *stubMenuExecutor) runLLMConfig(_ context.Context) error {
	s.llmCalls++
	return s.err
}

// TestBuildInspectArgs verifies inspect args are built from menu selections.
func TestBuildInspectArgs(t *testing.T) {
	cases := []struct {
		name    string
		options inspectMenuOptions
		want    []string
	}{
		{
			name: "local default",
			options: inspectMenuOptions{
				Source:    inspectSourceLocal,
				SourceDir: "/tmp/repo",
				Advanced: inspectAdvancedInput{
					Interactive: true,
				},
			},
			want: []string{"--source-dir", "/tmp/repo"},
		},
		{
			name: "graph selection",
			options: inspectMenuOptions{
				Source:    inspectSourceLocal,
				SourceDir: "/tmp/repo",
				GraphRef:  "graph-a",
			},
			want: []string{
				"--source-dir", "/tmp/repo",
				"--graph", "graph-a",
			},
		},
		{
			name: "address override",
			options: inspectMenuOptions{
				Source:     inspectSourceLocal,
				SourceDir:  "/tmp/repo",
				DgraphAddr: "localhost:9191",
			},
			want: []string{
				"--source-dir", "/tmp/repo",
				"--dgraph-addr", "localhost:9191",
			},
		},
		{
			name: "github enrich advanced",
			options: inspectMenuOptions{
				Source:         inspectSourceGitHub,
				SourceURL:      "https://github.com/charmbracelet/fang.git",
				SourceDir:      "/tmp/repo",
				EnrichmentMode: core.EnrichmentModeFull,
				Advanced: inspectAdvancedInput{
					ArtifactID:      "github.com/charmbracelet/fang",
					Branch:          "main",
					Commit:          "deadbeef",
					Ref:             "v0.4.4",
					Version:         "v0.4.4",
					RunID:           "inspect-123",
					Interactive:     false,
					SummaryProvider: "openai",
					SummaryModel:    "gpt-4o",
					EmbeddingModel:  "text-embedding-3-small",
				},
				AdvancedSet: true,
			},
			want: []string{
				"--source-url", "https://github.com/charmbracelet/fang.git",
				"--enrichment-mode", core.EnrichmentModeFull,
				"--artifact-id", "github.com/charmbracelet/fang",
				"--branch", "main",
				"--commit", "deadbeef",
				"--ref", "v0.4.4",
				"--version", "v0.4.4",
				"--run-id", "inspect-123",
				"--interactive=false",
				"--summary-provider", "openai",
				"--summary-model", "gpt-4o",
				"--embedding-model", "text-embedding-3-small",
			},
		},
	}

	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			got := buildInspectArgs(tc.options)
			if len(got) != len(tc.want) {
				t.Fatalf("expected %d args, got %d (%v)", len(tc.want), len(got), got)
			}
			for i := range tc.want {
				if got[i] != tc.want[i] {
					t.Fatalf("arg[%d] = %q, want %q", i, got[i], tc.want[i])
				}
			}
		})
	}
}

// TestBuildMCPArgs verifies MCP args are built from menu selections.
func TestBuildMCPArgs(t *testing.T) {
	got := buildMCPArgs(mcpOptions{Transport: "streamablehttp", ListenAddr: ":9000", EndpointPath: "/mcp"})
	want := []string{"--transport", "streamablehttp", "--listen", ":9000", "--endpoint", "/mcp"}
	if len(got) != len(want) {
		t.Fatalf("expected %d args, got %d (%v)", len(want), len(got), got)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("arg[%d] = %q, want %q", i, got[i], want[i])
		}
	}

	withGraphs := mcpOptions{
		Transport:    "streamablehttp",
		ListenAddr:   ":9000",
		EndpointPath: "/mcp",
		DefaultGraph: "local",
		GraphRefs:    []string{"local", "team"},
		DgraphStart: dgraphStartOptions{
			Enabled:  true,
			Name:     "hylla-dgraph-team",
			GRPCPort: 9999,
			HTTPPort: 8888,
			Image:    "dgraph/standalone:v25.1.0",
			Volume:   "hylla-dgraph-data-team",
		},
	}
	got = buildMCPArgs(withGraphs)
	want = []string{
		"--transport", "streamablehttp",
		"--listen", ":9000",
		"--endpoint", "/mcp",
		"--default-graph", "local",
		"--graph", "local",
		"--graph", "team",
		"--dgraph-start",
		"--dgraph-name", "hylla-dgraph-team",
		"--dgraph-grpc-port", "9999",
		"--dgraph-http-port", "8888",
		"--dgraph-image", "dgraph/standalone:v25.1.0",
		"--dgraph-volume", "hylla-dgraph-data-team",
	}
	if len(got) != len(want) {
		t.Fatalf("expected %d args, got %d (%v)", len(want), len(got), got)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("arg[%d] = %q, want %q", i, got[i], want[i])
		}
	}
}

// TestPlanFromSelections_InspectLocal verifies inspect plan normalization.
func TestPlanFromSelections_InspectLocal(t *testing.T) {
	plan, err := planFromSelections(menuActionInspect, inspectSourceLocal, " /tmp/repo ", "", "", "", core.EnrichmentModeFull, false, dgraphStartOptions{}, defaultInspectAdvancedInput(), mcpOptions{})
	if err != nil {
		t.Fatalf("planFromSelections: %v", err)
	}
	if plan.Action != menuActionInspect {
		t.Fatalf("action = %q, want %q", plan.Action, menuActionInspect)
	}
	if plan.Inspect.SourceDir != "/tmp/repo" {
		t.Fatalf("repo dir = %q, want %q", plan.Inspect.SourceDir, "/tmp/repo")
	}
	if plan.Inspect.EnrichmentMode != core.EnrichmentModeFull {
		t.Fatalf("expected full enrichment mode, got %q", plan.Inspect.EnrichmentMode)
	}
	if plan.Inspect.AdvancedSet {
		t.Fatalf("expected AdvancedSet false")
	}
}

// TestPlanFromSelections_InspectAdvanced verifies advanced selections are applied.
func TestPlanFromSelections_InspectAdvanced(t *testing.T) {
	adv := inspectAdvancedInput{ArtifactID: " github.com/charmbracelet/fang ", Interactive: false}
	plan, err := planFromSelections(menuActionInspect, inspectSourceGitHub, "", " https://github.com/charmbracelet/fang.git ", "", "", core.EnrichmentModeEmbeddingsOnly, true, dgraphStartOptions{}, adv, mcpOptions{})
	if err != nil {
		t.Fatalf("planFromSelections: %v", err)
	}
	if !plan.Inspect.AdvancedSet {
		t.Fatalf("expected AdvancedSet true")
	}
	if plan.Inspect.Advanced.ArtifactID != "github.com/charmbracelet/fang" {
		t.Fatalf("repo id = %q, want trimmed", plan.Inspect.Advanced.ArtifactID)
	}
	if plan.Inspect.SourceURL != "https://github.com/charmbracelet/fang.git" {
		t.Fatalf("repo url = %q, want trimmed", plan.Inspect.SourceURL)
	}
}

// TestPlanFromSelections_InspectLocalEmpty verifies local repo validation.
func TestPlanFromSelections_InspectLocalEmpty(t *testing.T) {
	_, err := planFromSelections(menuActionInspect, inspectSourceLocal, " ", "", "", "", core.EnrichmentModeStructuralOnly, false, dgraphStartOptions{}, inspectAdvancedInput{}, mcpOptions{})
	if err == nil {
		t.Fatalf("expected error for empty repo directory")
	}
}

// TestPlanFromSelections_InspectGitHubEmpty verifies GitHub repo validation.
func TestPlanFromSelections_InspectGitHubEmpty(t *testing.T) {
	_, err := planFromSelections(menuActionInspect, inspectSourceGitHub, "", " ", "", "", core.EnrichmentModeStructuralOnly, false, dgraphStartOptions{}, inspectAdvancedInput{}, mcpOptions{})
	if err == nil {
		t.Fatalf("expected error for empty repo url")
	}
}

// TestPlanFromSelections_InspectGraphConflict verifies graph/addr conflicts.
func TestPlanFromSelections_InspectGraphConflict(t *testing.T) {
	_, err := planFromSelections(menuActionInspect, inspectSourceLocal, "/tmp/repo", "", "graph-a", "localhost:9080", core.EnrichmentModeStructuralOnly, false, dgraphStartOptions{}, inspectAdvancedInput{}, mcpOptions{})
	if err == nil {
		t.Fatalf("expected error for graph/addr conflict")
	}
}

// TestPlanFromSelections_MCP verifies MCP selection handling.
func TestPlanFromSelections_MCP(t *testing.T) {
	plan, err := planFromSelections(menuActionMCP, inspectSourceLocal, "", "", "", "", core.EnrichmentModeStructuralOnly, false, dgraphStartOptions{}, inspectAdvancedInput{}, mcpOptions{Transport: "streamablehttp"})
	if err != nil {
		t.Fatalf("planFromSelections: %v", err)
	}
	if plan.Action != menuActionMCP {
		t.Fatalf("action = %q, want %q", plan.Action, menuActionMCP)
	}
	if plan.MCP.Transport != "streamablehttp" {
		t.Fatalf("transport = %q, want %q", plan.MCP.Transport, "streamablehttp")
	}
}

// TestPlanFromSelections_DgraphStart verifies dgraph start handling.
func TestPlanFromSelections_DgraphStart(t *testing.T) {
	plan, err := planFromSelections(menuActionDgraphStart, inspectSourceLocal, "", "", "", "", core.EnrichmentModeStructuralOnly, false, dgraphStartOptions{}, inspectAdvancedInput{}, mcpOptions{})
	if err != nil {
		t.Fatalf("planFromSelections: %v", err)
	}
	if plan.Action != menuActionDgraphStart {
		t.Fatalf("action = %q, want %q", plan.Action, menuActionDgraphStart)
	}
	if !plan.DgraphStart.Enabled {
		t.Fatalf("expected dgraph start enabled")
	}
}

// TestPlanFromSelections_Status verifies status handling.
func TestPlanFromSelections_Status(t *testing.T) {
	plan, err := planFromSelections(menuActionStatus, inspectSourceLocal, "", "", "", "", core.EnrichmentModeStructuralOnly, false, dgraphStartOptions{}, inspectAdvancedInput{}, mcpOptions{})
	if err != nil {
		t.Fatalf("planFromSelections: %v", err)
	}
	if plan.Action != menuActionStatus {
		t.Fatalf("action = %q, want %q", plan.Action, menuActionStatus)
	}
}

// TestPlanFromSelections_Unknown verifies unknown actions error.
func TestPlanFromSelections_Unknown(t *testing.T) {
	_, err := planFromSelections(menuAction("wat"), inspectSourceLocal, "", "", "", "", core.EnrichmentModeStructuralOnly, false, dgraphStartOptions{}, inspectAdvancedInput{}, mcpOptions{})
	if err == nil {
		t.Fatalf("expected error for unknown action")
	}
}

// TestExecuteInteractivePlan verifies executor methods are called per action.
func TestExecuteInteractivePlan(t *testing.T) {
	executor := &stubMenuExecutor{}
	plan := interactivePlan{Action: menuActionLLMConfig}
	if err := executeInteractivePlan(context.Background(), executor, plan); err != nil {
		t.Fatalf("executeInteractivePlan: %v", err)
	}
	if executor.llmCalls != 1 {
		t.Fatalf("expected llm-config to be called once")
	}
}

// TestExecuteInteractivePlan_Inspect verifies inspect execution wiring.
func TestExecuteInteractivePlan_Inspect(t *testing.T) {
	executor := &stubMenuExecutor{}
	plan := interactivePlan{
		Action: menuActionInspect,
		Inspect: inspectMenuOptions{
			Source:    inspectSourceLocal,
			SourceDir: "/tmp/repo",
		},
	}
	if err := executeInteractivePlan(context.Background(), executor, plan); err != nil {
		t.Fatalf("executeInteractivePlan: %v", err)
	}
	if len(executor.inspectArgs) == 0 || executor.inspectArgs[0] != "--source-dir" {
		t.Fatalf("expected inspect args to be set, got %v", executor.inspectArgs)
	}
}

// TestExecuteInteractivePlan_Error verifies executor errors propagate.
func TestExecuteInteractivePlan_Error(t *testing.T) {
	executor := &stubMenuExecutor{err: errors.New("boom")}
	plan := interactivePlan{Action: menuActionExit}
	if err := executeInteractivePlan(context.Background(), executor, plan); err != nil {
		t.Fatalf("exit action should not error: %v", err)
	}
	plan = interactivePlan{Action: menuActionMCP, MCP: mcpOptions{}}
	if err := executeInteractivePlan(context.Background(), executor, plan); err == nil {
		t.Fatalf("expected error from executor")
	}
}

// TestExecuteInteractivePlan_Dgraph verifies Dgraph start execution wiring.
func TestExecuteInteractivePlan_Dgraph(t *testing.T) {
	executor := &stubMenuExecutor{}
	plan := interactivePlan{Action: menuActionDgraphStart, DgraphStart: dgraphStartOptions{Enabled: true}}
	if err := executeInteractivePlan(context.Background(), executor, plan); err != nil {
		t.Fatalf("executeInteractivePlan: %v", err)
	}
	if executor.dgraphCalls != 1 {
		t.Fatalf("expected dgraph start to be called once")
	}
}

// TestExecuteInteractivePlan_Status verifies status execution wiring.
func TestExecuteInteractivePlan_Status(t *testing.T) {
	executor := &stubMenuExecutor{}
	plan := interactivePlan{Action: menuActionStatus}
	if err := executeInteractivePlan(context.Background(), executor, plan); err != nil {
		t.Fatalf("executeInteractivePlan: %v", err)
	}
	if executor.statusCalls != 1 {
		t.Fatalf("expected status view to be called once")
	}
}

// TestHasAdvancedStringOverrides verifies string override detection.
func TestHasAdvancedStringOverrides(t *testing.T) {
	if hasAdvancedStringOverrides(inspectAdvancedInput{}) {
		t.Fatalf("expected empty overrides to be false")
	}
	if !hasAdvancedStringOverrides(inspectAdvancedInput{ArtifactID: "github.com/example/repo"}) {
		t.Fatalf("expected repo ID override to be true")
	}
}

// TestNormalizeInspectAdvanced verifies trimming behavior for advanced overrides.
func TestNormalizeInspectAdvanced(t *testing.T) {
	options := normalizeInspectAdvanced(inspectAdvancedInput{ArtifactID: " repo ", Branch: " main "})
	if options.ArtifactID != "repo" || options.Branch != "main" {
		t.Fatalf("expected trimmed values, got %#v", options)
	}
}

// TestMenuDescription verifies menu description formatting.
func TestMenuDescription(t *testing.T) {
	got := menuDescription("Intro", []string{"- One", "- Two"}, "Hint")
	if got == "" {
		t.Fatalf("expected non-empty description")
	}
	if !strings.Contains(got, "Intro") || !strings.Contains(got, "Hint") {
		t.Fatalf("expected description to include intro and hint, got %q", got)
	}
}

// TestMenuDescription_Empty verifies empty inputs return empty string.
func TestMenuDescription_Empty(t *testing.T) {
	if got := menuDescription("", nil, ""); got != "" {
		t.Fatalf("expected empty description, got %q", got)
	}
}

// TestMenuValidationError_Error verifies validation error formatting.
func TestMenuValidationError_Error(t *testing.T) {
	err := &menuValidationError{title: "Repo URL required", detail: "repo url is required"}
	if err.Error() != "repo url is required" {
		t.Fatalf("unexpected error text: %q", err.Error())
	}
	err = &menuValidationError{title: "Repo URL required"}
	if err.Error() != "Repo URL required" {
		t.Fatalf("unexpected error fallback: %q", err.Error())
	}
}

// TestDefaultInspectAdvancedInput verifies defaults for advanced overrides.
func TestDefaultInspectAdvancedInput(t *testing.T) {
	options := defaultInspectAdvancedInput()
	if !options.Interactive {
		t.Fatalf("expected Interactive default to be true")
	}
}

// TestMCPTransportOptions verifies transport menu options include custom defaults.
func TestMCPTransportOptions(t *testing.T) {
	defaults := mcpTransportOptions("")
	if len(defaults) != 1 {
		t.Fatalf("expected 1 transport option, got %d", len(defaults))
	}
	custom := mcpTransportOptions("custom")
	if len(custom) != 2 {
		t.Fatalf("expected 2 transport options, got %d", len(custom))
	}
}

// TestParseOptionalPort verifies optional port parsing.
func TestParseOptionalPort(t *testing.T) {
	port, err := parseOptionalPort("")
	if err != nil {
		t.Fatalf("expected empty value to be ok: %v", err)
	}
	if port != 0 {
		t.Fatalf("expected port 0, got %d", port)
	}
	port, err = parseOptionalPort("8080")
	if err != nil {
		t.Fatalf("expected valid port: %v", err)
	}
	if port != 8080 {
		t.Fatalf("expected port 8080, got %d", port)
	}
	if _, err := parseOptionalPort("nope"); err == nil {
		t.Fatalf("expected invalid port to error")
	}
	if _, err := parseOptionalPort("-1"); err == nil {
		t.Fatalf("expected negative port to error")
	}
}

// TestMenuModelLifecycle verifies the Bubble Tea menu model behavior.
func TestMenuModelLifecycle(t *testing.T) {
	form := huh.NewForm(
		huh.NewGroup(
			huh.NewConfirm().Title("Confirm?"),
		),
	)
	model := newMenuModel(form)
	if model == nil || model.form == nil {
		t.Fatalf("expected menu model with form")
	}
	_ = model.Init()
	view := model.View()
	if view == "" {
		t.Fatalf("expected non-empty view")
	}
	updated, _ := model.Update(tea.KeyMsg{Type: tea.KeyCtrlC})
	finalModel, ok := updated.(*menuModel)
	if !ok {
		t.Fatalf("expected menu model after update")
	}
	if !finalModel.aborted {
		t.Fatalf("expected menu model to be aborted")
	}
}

// TestMenuModelUpdate verifies non-abort updates are handled.
func TestMenuModelUpdate(t *testing.T) {
	var input string
	form := huh.NewForm(
		huh.NewGroup(
			huh.NewInput().Title("Name").Value(&input),
		),
	)
	model := newMenuModel(form)
	updated, _ := model.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("a")})
	if updated == nil {
		t.Fatalf("expected updated model")
	}
}

// TestPromptInteractivePlan_Default verifies menu plan defaults are returned.
func TestPromptInteractivePlan_Default(t *testing.T) {
	original := runMenuProgram
	runMenuProgram = func(model tea.Model) (tea.Model, error) {
		if menu, ok := model.(*menuModel); ok && menu.form != nil {
			menu.form.State = huh.StateCompleted
		}
		return model, nil
	}
	t.Cleanup(func() { runMenuProgram = original })

	defaults := menuDefaults{
		SourceDir:    "/tmp/repo",
		MCP:          mcpOptions{Transport: "streamablehttp", ListenAddr: ":8090", EndpointPath: "/mcp"},
		DgraphGraphs: []dgraphGraphTarget{{Name: "local", Addr: "localhost:9080"}},
		MCPGraphs:    []menuGraphOption{{Name: "local", Label: "local (dgraph localhost:9080)"}},
		DefaultGraph: "local",
	}
	plan, err := promptInteractivePlan(defaults)
	if err != nil {
		t.Fatalf("promptInteractivePlan: %v", err)
	}
	if plan.Action != menuActionInspect {
		t.Fatalf("action = %q, want %q", plan.Action, menuActionInspect)
	}
}

// TestPromptDgraphUnavailable_Aborted verifies the prompt abort path.
func TestPromptDgraphUnavailable_Aborted(t *testing.T) {
	original := runMenuProgram
	runMenuProgram = func(model tea.Model) (tea.Model, error) {
		if menu, ok := model.(*menuModel); ok {
			menu.aborted = true
		}
		return model, nil
	}
	t.Cleanup(func() { runMenuProgram = original })

	err := promptDgraphUnavailable(&dgraphUnavailableError{addr: "localhost:9080"})
	if !errors.Is(err, huh.ErrUserAborted) {
		t.Fatalf("expected user aborted, got %v", err)
	}
}

// TestPromptPortInUse_Aborted verifies the port prompt abort path.
func TestPromptPortInUse_Aborted(t *testing.T) {
	original := runMenuProgram
	runMenuProgram = func(model tea.Model) (tea.Model, error) {
		if menu, ok := model.(*menuModel); ok {
			menu.aborted = true
		}
		return model, nil
	}
	t.Cleanup(func() { runMenuProgram = original })

	err := promptPortInUse(&portInUseError{addr: ":8080"})
	if !errors.Is(err, huh.ErrUserAborted) {
		t.Fatalf("expected user aborted, got %v", err)
	}
}

// TestPromptMenuValidation_Aborted verifies validation prompt abort behavior.
func TestPromptMenuValidation_Aborted(t *testing.T) {
	original := runMenuProgram
	runMenuProgram = func(model tea.Model) (tea.Model, error) {
		if menu, ok := model.(*menuModel); ok {
			menu.aborted = true
		}
		return model, nil
	}
	t.Cleanup(func() { runMenuProgram = original })

	err := promptMenuValidation(&menuValidationError{title: "Invalid", detail: "repo url is required"})
	if !errors.Is(err, huh.ErrUserAborted) {
		t.Fatalf("expected user aborted, got %v", err)
	}
}

// TestBuildMenuGraphOptions verifies graph option labeling.
func TestBuildMenuGraphOptions(t *testing.T) {
	config := core.Config{
		Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
		Graphs: core.GraphRegistry{
			"alpha": {Backend: "dgraph", Addr: "localhost:9090"},
			"beta":  {BaseURL: "https://graphs.example.com"},
		},
	}
	options := buildMenuGraphOptions(config)
	if len(options) != 2 {
		t.Fatalf("expected 2 graph options, got %d", len(options))
	}
	labels := map[string]string{}
	for _, option := range options {
		labels[option.Name] = option.Label
	}
	if labels["local"] != "local (dgraph localhost:9080)" {
		t.Fatalf("local label = %q", labels["local"])
	}
	if labels["alpha"] != "alpha (dgraph localhost:9090)" {
		t.Fatalf("alpha label = %q", labels["alpha"])
	}
}

// TestBuildMenuGraphOptions_LocalGraph verifies local graph de-duplication.
func TestBuildMenuGraphOptions_LocalGraph(t *testing.T) {
	config := core.Config{
		Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
		Graphs: core.GraphRegistry{
			"local": {Backend: "dgraph", Addr: "localhost:9090"},
		},
	}
	options := buildMenuGraphOptions(config)
	if len(options) != 1 {
		t.Fatalf("expected 1 graph option, got %d", len(options))
	}
	if options[0].Label != "local (dgraph localhost:9090)" {
		t.Fatalf("local label = %q", options[0].Label)
	}
}

// TestBuildMenuGraphOptions_LocalHylla verifies local fallback when hylla graph exists.
func TestBuildMenuGraphOptions_LocalHylla(t *testing.T) {
	config := core.Config{
		Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
		Graphs: core.GraphRegistry{
			"local": {Backend: "hylla", BaseURL: "https://example.com"},
		},
	}
	options := buildMenuGraphOptions(config)
	if len(options) != 1 {
		t.Fatalf("expected 1 graph option, got %d", len(options))
	}
	if options[0].Label != "local (dgraph localhost:9080)" {
		t.Fatalf("local label = %q", options[0].Label)
	}
}

// TestBuildMenuGraphOptions_EmptyAddr verifies fallback to config addr.
func TestBuildMenuGraphOptions_EmptyAddr(t *testing.T) {
	config := core.Config{
		Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
		Graphs: core.GraphRegistry{
			"graph-a": {Backend: "dgraph"},
		},
	}
	options := buildMenuGraphOptions(config)
	if len(options) != 2 {
		t.Fatalf("expected 2 graph options, got %d", len(options))
	}
	for _, option := range options {
		if option.Name == "graph-a" && option.Label != "graph-a (dgraph localhost:9080)" {
			t.Fatalf("graph-a label = %q", option.Label)
		}
	}
}

// TestDefaultInspectGraphChoice_Custom verifies fallback to custom when empty.
func TestDefaultInspectGraphChoice_Custom(t *testing.T) {
	defaults := menuDefaults{}
	if got := defaultInspectGraphChoice(defaults); got != "custom" {
		t.Fatalf("default choice = %q, want custom", got)
	}
}

// TestDefaultInspectGraphChoice_Default verifies selection from defaults.
func TestDefaultInspectGraphChoice_Default(t *testing.T) {
	defaults := menuDefaults{
		DgraphGraphs: []dgraphGraphTarget{{Name: "graph-a"}},
	}
	if got := defaultInspectGraphChoice(defaults); got != "graph-a" {
		t.Fatalf("default choice = %q, want graph-a", got)
	}
}

// TestBuildDgraphMenuOptions verifies custom option inclusion.
func TestBuildDgraphMenuOptions(t *testing.T) {
	options := buildDgraphMenuOptions([]dgraphGraphTarget{{Name: "graph-a"}})
	if len(options) != 2 {
		t.Fatalf("expected 2 options, got %d", len(options))
	}
}

// TestBuildDgraphMenuOptions_Label verifies label formatting without address.
func TestBuildDgraphMenuOptions_Label(t *testing.T) {
	options := buildDgraphMenuOptions([]dgraphGraphTarget{{Name: "graph-a"}})
	if options[0].Key != "graph-a (dgraph)" {
		t.Fatalf("expected label key, got %q", options[0].Key)
	}
	if options[0].Value != "graph-a" {
		t.Fatalf("expected value graph-a, got %q", options[0].Value)
	}
}

// TestBuildGraphMenuOptions_Label verifies fallback labeling.
func TestBuildGraphMenuOptions_Label(t *testing.T) {
	options := buildGraphMenuOptions([]menuGraphOption{{Name: "graph-a"}})
	if len(options) != 1 {
		t.Fatalf("expected 1 option, got %d", len(options))
	}
	if options[0].Key != "graph-a" {
		t.Fatalf("expected graph-a key, got %q", options[0].Key)
	}
	if options[0].Value != "graph-a" {
		t.Fatalf("expected label graph-a, got %q", options[0].Value)
	}
}

// TestBuildGraphMenuOptions_CustomLabel verifies label overrides.
func TestBuildGraphMenuOptions_CustomLabel(t *testing.T) {
	options := buildGraphMenuOptions([]menuGraphOption{{Name: "graph-a", Label: "graph-a (custom)"}})
	if len(options) != 1 {
		t.Fatalf("expected 1 option, got %d", len(options))
	}
	if options[0].Key != "graph-a (custom)" {
		t.Fatalf("expected custom label key, got %q", options[0].Key)
	}
}

// TestHandleInteractiveError_NonDgraph verifies non-dgraph errors are not handled.
func TestHandleInteractiveError_NonDgraph(t *testing.T) {
	handled, err := handleInteractiveError(errors.New("boom"))
	if handled {
		t.Fatalf("expected error to be unhandled")
	}
	if err != nil {
		t.Fatalf("expected nil err, got %v", err)
	}
}

// TestHandleInteractiveError_Dgraph verifies dgraph errors are handled.
func TestHandleInteractiveError_Dgraph(t *testing.T) {
	original := promptDgraphUnavailableFn
	promptDgraphUnavailableFn = func(_ *dgraphUnavailableError) error { return nil }
	t.Cleanup(func() { promptDgraphUnavailableFn = original })

	handled, err := handleInteractiveError(dgraphReachabilityError("localhost:9999"))
	if !handled {
		t.Fatalf("expected error to be handled")
	}
	if err != nil {
		t.Fatalf("expected nil err, got %v", err)
	}
}

// TestHandleInteractiveError_PortInUse verifies port errors are handled.
func TestHandleInteractiveError_PortInUse(t *testing.T) {
	original := promptPortInUseFn
	promptPortInUseFn = func(_ *portInUseError) error { return nil }
	t.Cleanup(func() { promptPortInUseFn = original })

	handled, err := handleInteractiveError(&portInUseError{addr: ":1"})
	if !handled {
		t.Fatalf("expected error to be handled")
	}
	if err != nil {
		t.Fatalf("expected nil err, got %v", err)
	}
}

// TestHandleInteractiveError_MenuValidation verifies menu validation errors are handled.
func TestHandleInteractiveError_MenuValidation(t *testing.T) {
	original := promptMenuValidationFn
	promptMenuValidationFn = func(_ *menuValidationError) error { return nil }
	t.Cleanup(func() { promptMenuValidationFn = original })

	handled, err := handleInteractiveError(&menuValidationError{title: "Missing repo", detail: "repo url is required"})
	if !handled {
		t.Fatalf("expected validation error to be handled")
	}
	if err != nil {
		t.Fatalf("expected nil err, got %v", err)
	}
}
