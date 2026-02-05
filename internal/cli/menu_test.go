// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"testing"
)

// stubMenuExecutor captures menu execution requests.
type stubMenuExecutor struct {
	inspectArgs []string
	mcpArgs     []string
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
				Source:  inspectSourceLocal,
				RepoDir: "/tmp/repo",
				Advanced: inspectAdvancedInput{
					Interactive: true,
				},
			},
			want: []string{"--repo-dir", "/tmp/repo"},
		},
		{
			name: "github enrich advanced",
			options: inspectMenuOptions{
				Source:  inspectSourceGitHub,
				RepoURL: "https://github.com/charmbracelet/fang.git",
				Enrich:  true,
				Advanced: inspectAdvancedInput{
					RepoID:          "github.com/charmbracelet/fang",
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
				"--repo-url", "https://github.com/charmbracelet/fang.git",
				"--enrich",
				"--repo-id", "github.com/charmbracelet/fang",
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
}

// TestPlanFromSelections_InspectLocal verifies inspect plan normalization.
func TestPlanFromSelections_InspectLocal(t *testing.T) {
	plan, err := planFromSelections(menuActionInspect, inspectSourceLocal, " /tmp/repo ", "", true, false, defaultInspectAdvancedInput(), mcpOptions{})
	if err != nil {
		t.Fatalf("planFromSelections: %v", err)
	}
	if plan.Action != menuActionInspect {
		t.Fatalf("action = %q, want %q", plan.Action, menuActionInspect)
	}
	if plan.Inspect.RepoDir != "/tmp/repo" {
		t.Fatalf("repo dir = %q, want %q", plan.Inspect.RepoDir, "/tmp/repo")
	}
	if !plan.Inspect.Enrich {
		t.Fatalf("expected enrich true")
	}
	if plan.Inspect.AdvancedSet {
		t.Fatalf("expected AdvancedSet false")
	}
}

// TestPlanFromSelections_InspectAdvanced verifies advanced selections are applied.
func TestPlanFromSelections_InspectAdvanced(t *testing.T) {
	adv := inspectAdvancedInput{RepoID: " github.com/charmbracelet/fang ", Interactive: false}
	plan, err := planFromSelections(menuActionInspect, inspectSourceGitHub, "", " https://github.com/charmbracelet/fang.git ", false, true, adv, mcpOptions{})
	if err != nil {
		t.Fatalf("planFromSelections: %v", err)
	}
	if !plan.Inspect.AdvancedSet {
		t.Fatalf("expected AdvancedSet true")
	}
	if plan.Inspect.Advanced.RepoID != "github.com/charmbracelet/fang" {
		t.Fatalf("repo id = %q, want trimmed", plan.Inspect.Advanced.RepoID)
	}
	if plan.Inspect.RepoURL != "https://github.com/charmbracelet/fang.git" {
		t.Fatalf("repo url = %q, want trimmed", plan.Inspect.RepoURL)
	}
}

// TestPlanFromSelections_InspectLocalEmpty verifies local repo validation.
func TestPlanFromSelections_InspectLocalEmpty(t *testing.T) {
	_, err := planFromSelections(menuActionInspect, inspectSourceLocal, " ", "", false, false, inspectAdvancedInput{}, mcpOptions{})
	if err == nil {
		t.Fatalf("expected error for empty repo directory")
	}
}

// TestPlanFromSelections_InspectGitHubEmpty verifies GitHub repo validation.
func TestPlanFromSelections_InspectGitHubEmpty(t *testing.T) {
	_, err := planFromSelections(menuActionInspect, inspectSourceGitHub, "", " ", false, false, inspectAdvancedInput{}, mcpOptions{})
	if err == nil {
		t.Fatalf("expected error for empty repo url")
	}
}

// TestPlanFromSelections_MCP verifies MCP selection handling.
func TestPlanFromSelections_MCP(t *testing.T) {
	plan, err := planFromSelections(menuActionMCP, inspectSourceLocal, "", "", false, false, inspectAdvancedInput{}, mcpOptions{Transport: "streamablehttp"})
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

// TestPlanFromSelections_Unknown verifies unknown actions error.
func TestPlanFromSelections_Unknown(t *testing.T) {
	_, err := planFromSelections(menuAction("wat"), inspectSourceLocal, "", "", false, false, inspectAdvancedInput{}, mcpOptions{})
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
			RepoDir: "/tmp/repo",
		},
	}
	if err := executeInteractivePlan(context.Background(), executor, plan); err != nil {
		t.Fatalf("executeInteractivePlan: %v", err)
	}
	if len(executor.inspectArgs) == 0 || executor.inspectArgs[0] != "--repo-dir" {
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

// TestHasAdvancedStringOverrides verifies string override detection.
func TestHasAdvancedStringOverrides(t *testing.T) {
	if hasAdvancedStringOverrides(inspectAdvancedInput{}) {
		t.Fatalf("expected empty overrides to be false")
	}
	if !hasAdvancedStringOverrides(inspectAdvancedInput{RepoID: "github.com/example/repo"}) {
		t.Fatalf("expected repo ID override to be true")
	}
}

// TestNormalizeInspectAdvanced verifies trimming behavior for advanced overrides.
func TestNormalizeInspectAdvanced(t *testing.T) {
	options := normalizeInspectAdvanced(inspectAdvancedInput{RepoID: " repo ", Branch: " main "})
	if options.RepoID != "repo" || options.Branch != "main" {
		t.Fatalf("expected trimmed values, got %#v", options)
	}
}

// TestMenuDescription verifies menu description formatting.
func TestMenuDescription(t *testing.T) {
	got := menuDescription("Intro", []string{"- One", "- Two"}, "Hint")
	if got == "" {
		t.Fatalf("expected non-empty description")
	}
	if got[len(got)-1:] != "\n" {
		t.Fatalf("expected trailing newline, got %q", got)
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
