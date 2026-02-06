// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/cli/tui"
	"github.com/evanmschultz/hylla/internal/core"
)

// TestIsDgraphContainerRunning verifies status string detection.
func TestIsDgraphContainerRunning(t *testing.T) {
	if !isDgraphContainerRunning("Up 2 minutes") {
		t.Fatalf("expected running for Up status")
	}
	if isDgraphContainerRunning("Exited (0) 2 minutes ago") {
		t.Fatalf("expected not running for exited status")
	}
	if isDgraphContainerRunning("") {
		t.Fatalf("expected not running for empty status")
	}
}

// TestIsValidDgraphAddr verifies Dgraph address validation.
func TestIsValidDgraphAddr(t *testing.T) {
	cases := []struct {
		addr string
		want bool
	}{
		{addr: "localhost:9080", want: true},
		{addr: "dgraph://localhost:9080", want: true},
		{addr: "https://api.hylla.ai", want: false},
		{addr: "localhost", want: false},
		{addr: "", want: false},
	}
	for _, tc := range cases {
		if got := isValidDgraphAddr(tc.addr); got != tc.want {
			t.Fatalf("isValidDgraphAddr(%q) = %v, want %v", tc.addr, got, tc.want)
		}
	}
}

// TestTUIDgraphGraphOptions_RunningContainers verifies graph options use running Docker instances.
func TestTUIDgraphGraphOptions_RunningContainers(t *testing.T) {
	original := listDgraphContainersFn
	listDgraphContainersFn = func(_ context.Context) ([]dgraphContainerStatus, error) {
		return []dgraphContainerStatus{
			{
				Name:   "hylla-dgraph",
				Status: "Up 2 minutes",
				Ports:  "0.0.0.0:8080->8080/tcp, 0.0.0.0:9080->9080/tcp",
			},
			{
				Name:   "hylla-dgraph-alt",
				Status: "Up 1 minute",
				Ports:  "0.0.0.0:8180->8080/tcp, 0.0.0.0:9180->9080/tcp",
			},
			{
				Name:   "hylla-dgraph-off",
				Status: "Exited (0) 1 minute ago",
				Ports:  "0.0.0.0:8280->8080/tcp, 0.0.0.0:9280->9080/tcp",
			},
		}, nil
	}
	t.Cleanup(func() { listDgraphContainersFn = original })

	config := core.Config{
		Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
		Graphs: core.GraphRegistry{
			"local": {Backend: "dgraph", Addr: "localhost:9080"},
			"alt":   {Backend: "dgraph", Addr: "localhost:9180"},
			"remote": {
				Backend: "hylla",
				BaseURL: "https://example.test",
			},
		},
	}
	service := newTUIService(&Runner{config: config})
	options, err := service.DgraphGraphOptions(context.Background())
	if err != nil {
		t.Fatalf("DgraphGraphOptions: %v", err)
	}
	if len(options) != 2 {
		t.Fatalf("options length = %d, want 2", len(options))
	}
	gotAddrs := map[string]struct{}{}
	for _, option := range options {
		gotAddrs[option.Addr] = struct{}{}
	}
	if _, ok := gotAddrs["localhost:9080"]; !ok {
		t.Fatalf("expected graph option for localhost:9080")
	}
	if _, ok := gotAddrs["localhost:9180"]; !ok {
		t.Fatalf("expected graph option for localhost:9180")
	}
	if len(service.session.graphAddrOverrides) != 2 {
		t.Fatalf("graph overrides = %d, want 2", len(service.session.graphAddrOverrides))
	}
}

// TestTUIService_Config verifies config passthrough from the runner.
func TestTUIService_Config(t *testing.T) {
	config := core.Config{CLI: core.CLIConfig{LogLevel: "info"}}
	service := newTUIService(&Runner{config: config})
	if got := service.Config().CLI.LogLevel; got != "info" {
		t.Fatalf("log level = %q, want %q", got, "info")
	}
}

// TestTUIService_Config_Uninitialized verifies empty config for nil services.
func TestTUIService_Config_Uninitialized(t *testing.T) {
	var service *tuiService
	config := service.Config()
	if config.Dgraph.Addr != "" {
		t.Fatalf("expected empty dgraph addr, got %q", config.Dgraph.Addr)
	}
}

// TestTUIService_ListDgraphContainers verifies container status formatting.
func TestTUIService_ListDgraphContainers(t *testing.T) {
	original := listDgraphContainersFn
	listDgraphContainersFn = func(_ context.Context) ([]dgraphContainerStatus, error) {
		return []dgraphContainerStatus{{
			Name:   "hylla-dgraph",
			Status: "Up 2 minutes",
			Ports:  "0.0.0.0:8080->8080/tcp, 0.0.0.0:9080->9080/tcp",
		}}, nil
	}
	t.Cleanup(func() { listDgraphContainersFn = original })

	service := newTUIService(&Runner{config: core.Config{}})
	containers, err := service.ListDgraphContainers(context.Background())
	if err != nil {
		t.Fatalf("ListDgraphContainers: %v", err)
	}
	if len(containers) != 1 {
		t.Fatalf("containers length = %d, want 1", len(containers))
	}
	if containers[0].Name != "hylla-dgraph" {
		t.Fatalf("container name = %q, want %q", containers[0].Name, "hylla-dgraph")
	}
	if containers[0].Ports == "" {
		t.Fatalf("expected formatted ports")
	}
}

// TestTUIService_DgraphDefaults verifies the default Docker values are surfaced.
func TestTUIService_DgraphDefaults(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	defaults := service.DgraphDefaults()
	if defaults.Name != defaultDgraphName {
		t.Fatalf("name = %q, want %q", defaults.Name, defaultDgraphName)
	}
	if defaults.GRPCPort != defaultDgraphGRPCPort {
		t.Fatalf("grpc port = %d, want %d", defaults.GRPCPort, defaultDgraphGRPCPort)
	}
	if defaults.HTTPPort != defaultDgraphHTTPPort {
		t.Fatalf("http port = %d, want %d", defaults.HTTPPort, defaultDgraphHTTPPort)
	}
}

// TestTUIService_MCPGraphOptions verifies MCP graph options reuse Dgraph options.
func TestTUIService_MCPGraphOptions(t *testing.T) {
	original := listDgraphContainersFn
	listDgraphContainersFn = func(_ context.Context) ([]dgraphContainerStatus, error) {
		return []dgraphContainerStatus{{
			Name:   "hylla-dgraph",
			Status: "Up 2 minutes",
			Ports:  "0.0.0.0:8080->8080/tcp, 0.0.0.0:9080->9080/tcp",
		}}, nil
	}
	t.Cleanup(func() { listDgraphContainersFn = original })

	config := core.Config{
		Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
		Graphs: core.GraphRegistry{
			"local": {Backend: "dgraph", Addr: "localhost:9080"},
		},
	}
	service := newTUIService(&Runner{config: config})
	options, err := service.MCPGraphOptions(context.Background())
	if err != nil {
		t.Fatalf("MCPGraphOptions: %v", err)
	}
	if len(options) != 1 {
		t.Fatalf("options length = %d, want 1", len(options))
	}
	if options[0].Addr != "localhost:9080" {
		t.Fatalf("option addr = %q, want %q", options[0].Addr, "localhost:9080")
	}
}

// TestTUIService_EnvWrappers verifies env helper passthroughs.
func TestTUIService_EnvWrappers(t *testing.T) {
	dir := t.TempDir()
	t.Setenv(hyllaHomeEnv, dir)

	service := newTUIService(&Runner{config: core.Config{}})
	if err := service.UpsertEnvEntry("OPENAI_API_KEY", "token"); err != nil {
		t.Fatalf("UpsertEnvEntry: %v", err)
	}
	entries, err := service.ReadEnvFile()
	if err != nil {
		t.Fatalf("ReadEnvFile: %v", err)
	}
	if entries["OPENAI_API_KEY"] != "token" {
		t.Fatalf("env entry = %q, want %q", entries["OPENAI_API_KEY"], "token")
	}
}

// TestInspectOptionsFromPlan verifies repo dir precedence and advanced overrides.
func TestInspectOptionsFromPlan(t *testing.T) {
	plan := tui.InspectPlan{
		RepoDir:     "ignored",
		RepoURL:     "https://github.com/org/repo.git",
		GraphRef:    "local",
		DgraphAddr:  "localhost:9080",
		Enrich:      true,
		Ref:         "v0.1.0",
		Version:     "v0.1.0",
		RunID:       "run-01",
		AdvancedSet: true,
		Advanced: tui.InspectAdvanced{
			RepoID:          "org/repo",
			Branch:          "main",
			Commit:          "deadbeef",
			SummaryProvider: "openai",
			SummaryModel:    "gpt-4o-mini",
			EmbeddingModel:  "text-embedding-3-small",
		},
	}
	options := inspectOptionsFromPlan(plan)
	if options.RepoDir != "" {
		t.Fatalf("repo dir = %q, want empty", options.RepoDir)
	}
	if options.RepoURL != "https://github.com/org/repo.git" {
		t.Fatalf("repo url = %q, want %q", options.RepoURL, "https://github.com/org/repo.git")
	}
	if options.RepoID != "org/repo" || options.Branch != "main" || options.Commit != "deadbeef" {
		t.Fatalf("advanced overrides not applied: %#v", options)
	}
}

// TestMapDgraphUnavailable verifies error mapping for Dgraph connectivity.
func TestMapDgraphUnavailable(t *testing.T) {
	mapped := mapDgraphUnavailable(&dgraphUnavailableError{addr: "localhost:9080"})
	var tuiErr *tui.DgraphUnavailableError
	if !errors.As(mapped, &tuiErr) {
		t.Fatalf("expected tui dgraph unavailable error, got %T", mapped)
	}
	mapped = mapDgraphUnavailable(errors.New("missing dgraph addr"))
	if !errors.As(mapped, &tuiErr) {
		t.Fatalf("expected tui dgraph unavailable error for missing addr")
	}
}

// TestTUIService_LLMConfigReport verifies LLM report generation.
func TestTUIService_LLMConfigReport(t *testing.T) {
	config := core.Config{
		Providers: core.ProviderRegistry{
			"openai": {Type: "openai", APIKeyEnv: "OPENAI_API_KEY"},
		},
		Enrichment: core.EnrichmentConfig{
			ProviderRef: "openai",
			Model:       "gpt-4o-mini",
		},
		Embedding: core.EmbeddingConfig{
			ProviderRef: "openai",
			Model:       "text-embedding-3-small",
		},
	}
	service := newTUIService(&Runner{config: config})
	report, err := service.LLMConfigReport(context.Background())
	if err != nil {
		t.Fatalf("LLMConfigReport: %v", err)
	}
	if !strings.Contains(report, "LLM config") {
		t.Fatalf("unexpected report: %q", report)
	}
}

// TestTUIService_ReadEnvFile_NoFile verifies missing env files return empty maps.
func TestTUIService_ReadEnvFile_NoFile(t *testing.T) {
	dir := t.TempDir()
	t.Setenv(hyllaHomeEnv, dir)

	service := newTUIService(&Runner{config: core.Config{}})
	entries, err := service.ReadEnvFile()
	if err != nil {
		t.Fatalf("ReadEnvFile: %v", err)
	}
	if len(entries) != 0 {
		t.Fatalf("expected empty entries, got %#v", entries)
	}
}

// TestTUIService_MCPInstances verifies MCP instance snapshots are returned.
func TestTUIService_MCPInstances(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	service.session.mcpInstances = []*mcpInstance{{
		ID:         "mcp-01",
		ListenAddr: ":8090",
		Endpoint:   "/mcp",
		Logs:       newLogBuffer(10),
	}}
	instances := service.MCPInstances()
	if len(instances) != 1 {
		t.Fatalf("instances length = %d, want 1", len(instances))
	}
	if instances[0].ID != "mcp-01" {
		t.Fatalf("instance id = %q, want %q", instances[0].ID, "mcp-01")
	}
}

// TestTUIService_StopMCP verifies MCP shutdown is dispatched by ID.
func TestTUIService_StopMCP(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	instance := &mcpInstance{ID: "mcp-02"}
	service.session.mcpInstances = []*mcpInstance{instance}
	if err := service.StopMCP(context.Background(), "mcp-02"); err != nil {
		t.Fatalf("StopMCP: %v", err)
	}
	if !instance.stopOnce {
		t.Fatalf("expected instance to be marked stopped")
	}
}

// TestTUIService_InspectInstances verifies inspect instance snapshots are returned.
func TestTUIService_InspectInstances(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	done := make(chan error, 1)
	service.session.inspectRuns = []*inspectInstance{{
		ID:   "inspect-01",
		Logs: newLogBuffer(10),
		Done: done,
	}}
	instances := service.InspectInstances()
	if len(instances) != 1 {
		t.Fatalf("instances length = %d, want 1", len(instances))
	}
	if instances[0].ID != "inspect-01" {
		t.Fatalf("instance id = %q, want %q", instances[0].ID, "inspect-01")
	}
}

// TestTUIService_StartDgraph_Uninitialized verifies guardrail errors for missing services.
func TestTUIService_StartDgraph_Uninitialized(t *testing.T) {
	var service *tuiService
	if err := service.StartDgraph(context.Background(), tui.DgraphStartOptions{}); err == nil {
		t.Fatalf("expected start dgraph error")
	}
}

// TestTUIService_StartMCP_Uninitialized verifies guardrail errors for missing services.
func TestTUIService_StartMCP_Uninitialized(t *testing.T) {
	var service *tuiService
	if _, err := service.StartMCP(context.Background(), tui.MCPOptions{}); err == nil {
		t.Fatalf("expected start mcp error")
	}
}

// TestTUIService_StartInspect_Uninitialized verifies guardrail errors for missing services.
func TestTUIService_StartInspect_Uninitialized(t *testing.T) {
	var service *tuiService
	if _, err := service.StartInspect(context.Background(), tui.InspectPlan{}); err == nil {
		t.Fatalf("expected start inspect error")
	}
}
