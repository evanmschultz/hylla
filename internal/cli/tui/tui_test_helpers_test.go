// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"errors"
	"strings"
	"testing"
	"time"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/x/exp/teatest"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/resources/llm"
)

const (
	// teatestWidth is the fixed terminal width used by Bubble Tea program tests.
	teatestWidth = 100
	// teatestHeight is the fixed terminal height used by Bubble Tea program tests.
	teatestHeight = 32
	// teatestTimeout bounds program shutdown for deterministic tests.
	teatestTimeout = 3 * time.Second
)

// newTeatestModel creates a Bubble Tea test harness with deterministic defaults.
func newTeatestModel(tb testing.TB, model tea.Model) *teatest.TestModel {
	tb.Helper()
	tm := teatest.NewTestModel(
		tb,
		model,
		teatest.WithInitialTermSize(teatestWidth, teatestHeight),
	)
	tb.Cleanup(func() {
		_ = tm.Quit()
		tm.WaitFinished(tb, teatest.WithFinalTimeout(teatestTimeout))
	})
	return tm
}

// stubLogBuffer is a lightweight LogBuffer implementation for tests.
type stubLogBuffer struct {
	content string
	changed bool
}

// String returns the buffered log content.
func (s *stubLogBuffer) String() string {
	if s == nil {
		return ""
	}
	return s.content
}

// ConsumeChanged reports whether the buffer changed since the last call.
func (s *stubLogBuffer) ConsumeChanged() bool {
	if s == nil {
		return false
	}
	if s.changed {
		s.changed = false
		return true
	}
	return false
}

// stubService implements Service for unit tests.
type stubService struct {
	config                  core.Config
	structuredModels        llm.StructuredModelAllowlist
	dgraphContainers        []DgraphContainer
	dgraphOptions           []GraphOption
	mcpOptions              []GraphOption
	mcpInstances            []MCPInstance
	inspectInstances        []InspectInstance
	startDgraphErr          error
	startMCPFn              func(MCPOptions) (*MCPInstance, error)
	startInspectFn          func(InspectPlan) (*InspectInstance, error)
	startInspectBatchFn     func(InspectPlan) (*InspectInstance, error)
	startUpdateArtifactsFn  func(UpdateArtifactsRequest) (*InspectInstance, error)
	resolveSourceVersionFn  func(InspectPlan) (RepoVersionOptions, error)
	resolveSourceCommitsFn  func(InspectPlan, int) ([]RepoCommitOption, error)
	resolveVersionFn        func(string, string, string) (RepoVersionOptions, error)
	resolveCommitsFn        func(string, string, string, int) ([]RepoCommitOption, error)
	knownReposFn            func() ([]KnownGitHubRepoOption, error)
	repoDeleteOptionsFn     func() ([]RepoDeleteOption, error)
	repoDeletePreviewFn     func(string) (RepoDeletePreview, error)
	deleteRepoBranchFn      func(string, string) error
	deleteRepoFn            func(string) error
	updateArtifactOptionsFn func() ([]UpdateArtifactOption, error)
	updateArtifactsFn       func(UpdateArtifactsRequest) error
	setUpdatePolicyFn       func(UpdatePolicyRequest) error
	llmConfigReport         string
	graphListFn             func() ([]GraphOption, error)
	searchGraphFn           func(SearchRequest) (SearchResponse, error)
	searchFn                func(SearchRequest) ([]SearchResult, error)
	artifactListFn          func(ArtifactListRequest) (ArtifactListResponse, error)
	artifactOverviewFn      func(ArtifactOverviewRequest) (ArtifactOverviewResponse, error)
	nodeFullFn              func(NodeFullRequest) (NodeFullResponse, error)
	refsFindFn              func(RefsFindRequest) (RefsFindResponse, error)
	graphNavFn              func(GraphNavRequest) (GraphNavResponse, error)
	chatFn                  func(ChatRequest) (string, error)
	mcpChatFn               func(MCPChatRequest) (string, error)
	envPath                 string
	envEntries              map[string]string
	upsertEnvErr            error
	stopMCPFn               func(string) error
	dismissMCPFn            func(string) error
	stopInspectFn           func(string) error
	dismissInspectFn        func(string) error
	saveSettingsFn          func(TUISettingsPatch) error
	savedSettings           []TUISettingsPatch
}

// StructuredModelAllowlist returns the stub structured-output model snapshot.
func (s *stubService) StructuredModelAllowlist() llm.StructuredModelAllowlist {
	if s == nil {
		return llm.StructuredModelAllowlist{}
	}
	return s.structuredModels
}

// Config returns the stub configuration.
func (s *stubService) Config() core.Config {
	if s == nil {
		return core.Config{}
	}
	return s.config
}

// ListDgraphContainers returns stubbed container data.
func (s *stubService) ListDgraphContainers(_ context.Context) ([]DgraphContainer, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	return s.dgraphContainers, nil
}

// StartDgraph records a Dgraph start request.
func (s *stubService) StartDgraph(_ context.Context, _ DgraphStartOptions) error {
	if s == nil {
		return errors.New("service unavailable")
	}
	return s.startDgraphErr
}

// DgraphDefaults returns stubbed defaults.
func (s *stubService) DgraphDefaults() DgraphStartOptions {
	if s == nil {
		return DgraphStartOptions{}
	}
	return DgraphStartOptions{
		Name:     "hylla-dgraph",
		GRPCPort: 9080,
		HTTPPort: 8080,
		Image:    "dgraph/standalone:v25.1.0",
		Volume:   "hylla-dgraph-data",
	}
}

// DgraphGraphOptions returns stubbed Dgraph graph options.
func (s *stubService) DgraphGraphOptions(_ context.Context) ([]GraphOption, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	if len(s.dgraphOptions) > 0 {
		return s.dgraphOptions, nil
	}
	return []GraphOption{{Name: "local", Label: "local (dgraph localhost:9080)"}}, nil
}

// MCPGraphOptions returns stubbed MCP graph options.
func (s *stubService) MCPGraphOptions(ctx context.Context) ([]GraphOption, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	if len(s.mcpOptions) > 0 {
		return s.mcpOptions, nil
	}
	return s.DgraphGraphOptions(ctx)
}

// GraphList returns stubbed graph targets.
func (s *stubService) GraphList(ctx context.Context) ([]GraphOption, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	if s.graphListFn != nil {
		return s.graphListFn()
	}
	return s.MCPGraphOptions(ctx)
}

// StartMCP launches a stub MCP server.
func (s *stubService) StartMCP(_ context.Context, opts MCPOptions) (*MCPInstance, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	if s.startMCPFn != nil {
		return s.startMCPFn(opts)
	}
	return &MCPInstance{
		ID:         "mcp-1",
		ListenAddr: opts.ListenAddr,
		Endpoint:   opts.Endpoint,
		GraphRefs:  append([]string{}, opts.GraphRefs...),
		Status:     "running",
		Logs:       &stubLogBuffer{content: "mcp logs", changed: true},
	}, nil
}

// StopMCP stops a stub MCP server.
func (s *stubService) StopMCP(_ context.Context, id string) error {
	if s == nil {
		return errors.New("service unavailable")
	}
	if s.stopMCPFn != nil {
		return s.stopMCPFn(id)
	}
	return nil
}

// DismissMCP dismisses a terminal stub MCP server.
func (s *stubService) DismissMCP(_ context.Context, id string) error {
	if s == nil {
		return errors.New("service unavailable")
	}
	if s.dismissMCPFn != nil {
		return s.dismissMCPFn(id)
	}
	return nil
}

// MCPInstances returns stubbed MCP instances.
func (s *stubService) MCPInstances() []MCPInstance {
	if s == nil {
		return nil
	}
	return s.mcpInstances
}

// MCPChatCompletion returns a stubbed MCP-backed chat response.
func (s *stubService) MCPChatCompletion(_ context.Context, req MCPChatRequest) (string, error) {
	if s == nil {
		return "", errors.New("service unavailable")
	}
	if s.mcpChatFn != nil {
		return s.mcpChatFn(req)
	}
	return "mcp chat response", nil
}

// InspectInstances returns stubbed ingest instances.
func (s *stubService) InspectInstances() []InspectInstance {
	if s == nil {
		return nil
	}
	return s.inspectInstances
}

// StartInspect launches a stub ingest job.
func (s *stubService) StartInspect(_ context.Context, plan InspectPlan) (*InspectInstance, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	if s.startInspectFn != nil {
		return s.startInspectFn(plan)
	}
	return &InspectInstance{
		ID:     "inspect-1",
		Title:  "Ingest inspect-1",
		Status: "running",
		Logs:   &stubLogBuffer{content: "inspect logs", changed: true},
	}, nil
}

// StartInspectBatch launches a stub batch ingest job.
func (s *stubService) StartInspectBatch(_ context.Context, plan InspectPlan) (*InspectInstance, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	if s.startInspectBatchFn != nil {
		return s.startInspectBatchFn(plan)
	}
	hasVersion := false
	for _, version := range plan.BatchVersions {
		if strings.TrimSpace(version) != "" {
			hasVersion = true
			break
		}
	}
	if !hasVersion {
		return nil, errors.New("no module versions were selected")
	}
	return &InspectInstance{
		ID:     "inspect-batch-1",
		Title:  "Batch ingest inspect-batch-1",
		Status: "running",
		Logs:   &stubLogBuffer{content: "batch inspect logs", changed: true},
	}, nil
}

// StopInspect stops a stub ingest instance.
func (s *stubService) StopInspect(_ context.Context, id string) error {
	if s == nil {
		return errors.New("service unavailable")
	}
	if s.stopInspectFn != nil {
		return s.stopInspectFn(id)
	}
	return nil
}

// DismissInspect dismisses a terminal stub ingest instance.
func (s *stubService) DismissInspect(_ context.Context, id string) error {
	if s == nil {
		return errors.New("service unavailable")
	}
	if s.dismissInspectFn != nil {
		return s.dismissInspectFn(id)
	}
	return nil
}

// ResolveRepoVersion returns stubbed version metadata.
func (s *stubService) ResolveRepoVersion(_ context.Context, repoURL string, runID string, branch string) (RepoVersionOptions, error) {
	if s == nil {
		return RepoVersionOptions{}, errors.New("service unavailable")
	}
	if s.resolveVersionFn != nil {
		return s.resolveVersionFn(repoURL, runID, branch)
	}
	return RepoVersionOptions{
		RunID:         runID,
		LatestRelease: "v0.1.0",
		LatestSemver:  "v0.1.0",
		DefaultBranch: "main",
		Versioned:     true,
		BranchOptions: []RepoBranchOption{
			{Name: "main", Display: "main (default)"},
		},
	}, nil
}

// ResolveSourceVersion returns stubbed version metadata for local or remote sources.
func (s *stubService) ResolveSourceVersion(_ context.Context, plan InspectPlan) (RepoVersionOptions, error) {
	if s == nil {
		return RepoVersionOptions{}, errors.New("service unavailable")
	}
	if s.resolveSourceVersionFn != nil {
		return s.resolveSourceVersionFn(plan)
	}
	return s.ResolveRepoVersion(context.Background(), plan.SourceURL, plan.RunID, plan.Branch)
}

// ResolveRepoCommits returns stubbed commit picker options.
func (s *stubService) ResolveRepoCommits(_ context.Context, repoURL string, runID string, branch string, limit int) ([]RepoCommitOption, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	if s.resolveCommitsFn != nil {
		return s.resolveCommitsFn(repoURL, runID, branch, limit)
	}
	return []RepoCommitOption{
		{Hash: "abc1234", Display: "abc1234 (HEAD -> main) latest"},
		{Hash: "def5678", Display: "def5678 previous"},
	}, nil
}

// ResolveSourceCommits returns stubbed commit picker options for local or remote sources.
func (s *stubService) ResolveSourceCommits(_ context.Context, plan InspectPlan, limit int) ([]RepoCommitOption, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	if s.resolveSourceCommitsFn != nil {
		return s.resolveSourceCommitsFn(plan, limit)
	}
	return s.ResolveRepoCommits(context.Background(), plan.SourceURL, plan.RunID, plan.Branch, limit)
}

// KnownGitHubRepoInputs returns stubbed known GitHub repo suggestions.
func (s *stubService) KnownGitHubRepoInputs(_ context.Context) ([]KnownGitHubRepoOption, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	if s.knownReposFn != nil {
		return s.knownReposFn()
	}
	return nil, nil
}

// RepoDeleteOptions returns stubbed repo delete picker rows.
func (s *stubService) RepoDeleteOptions(_ context.Context) ([]RepoDeleteOption, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	if s.repoDeleteOptionsFn != nil {
		return s.repoDeleteOptionsFn()
	}
	return nil, nil
}

// RepoDeletePreview returns stubbed repo delete confirmation data.
func (s *stubService) RepoDeletePreview(_ context.Context, repoID string) (RepoDeletePreview, error) {
	if s == nil {
		return RepoDeletePreview{}, errors.New("service unavailable")
	}
	if s.repoDeletePreviewFn != nil {
		return s.repoDeletePreviewFn(repoID)
	}
	return RepoDeletePreview{
		ArtifactID:    repoID,
		DefaultBranch: "main",
		HasRepoIndex:  true,
		Branches: []RepoDeleteBranch{
			{Name: "main", Display: "main", CurrentSnapshot: 1, LastProcessedCommit: "abc1234"},
		},
	}, nil
}

// DeleteRepoBranch records a stub branch deletion request.
func (s *stubService) DeleteRepoBranch(_ context.Context, repoID string, branch string) error {
	if s == nil {
		return errors.New("service unavailable")
	}
	if s.deleteRepoBranchFn != nil {
		return s.deleteRepoBranchFn(repoID, branch)
	}
	return nil
}

// DeleteRepo records a stub repo deletion request.
func (s *stubService) DeleteRepo(_ context.Context, repoID string) error {
	if s == nil {
		return errors.New("service unavailable")
	}
	if s.deleteRepoFn != nil {
		return s.deleteRepoFn(repoID)
	}
	return nil
}

// UpdateArtifactOptions returns stubbed update picker rows.
func (s *stubService) UpdateArtifactOptions(_ context.Context) ([]UpdateArtifactOption, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	if s.updateArtifactOptionsFn != nil {
		return s.updateArtifactOptionsFn()
	}
	return []UpdateArtifactOption{
		{
			TargetID:        "github.com/acme/project@main",
			Display:         "acme/project@main",
			Branch:          "main",
			Mode:            "floating_branch",
			ActionClass:     "structural_update",
			Reason:          "structural update",
			RequestedRef:    "main",
			TargetCommit:    "abc1234",
			Selectable:      true,
			ArtifactRefs:    []string{"github.com/acme/project@main"},
			ActionableCount: 1,
			LineageCount:    1,
		},
	}, nil
}

// StartUpdateArtifacts launches a stub update job.
func (s *stubService) StartUpdateArtifacts(_ context.Context, req UpdateArtifactsRequest) (*InspectInstance, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	if s.startUpdateArtifactsFn != nil {
		return s.startUpdateArtifactsFn(req)
	}
	if len(req.TargetIDs) == 0 {
		return nil, errors.New("no target ids were selected")
	}
	return &InspectInstance{
		ID:     "inspect-update-1",
		Title:  "Update ingested data",
		Status: "running",
		Logs:   &stubLogBuffer{content: "update logs", changed: true},
	}, nil
}

// UpdateArtifacts records a stub update batch request.
func (s *stubService) UpdateArtifacts(_ context.Context, req UpdateArtifactsRequest) error {
	if s == nil {
		return errors.New("service unavailable")
	}
	if s.updateArtifactsFn != nil {
		return s.updateArtifactsFn(req)
	}
	if len(req.TargetIDs) == 0 {
		return errors.New("no target ids were selected")
	}
	return nil
}

// SetUpdatePolicy records a stub update-policy request.
func (s *stubService) SetUpdatePolicy(_ context.Context, req UpdatePolicyRequest) error {
	if s == nil {
		return errors.New("service unavailable")
	}
	if s.setUpdatePolicyFn != nil {
		return s.setUpdatePolicyFn(req)
	}
	if strings.TrimSpace(req.ArtifactRef) == "" {
		return errors.New("artifact ref is empty")
	}
	if strings.TrimSpace(req.Mode) == "" {
		return errors.New("mode is empty")
	}
	return nil
}

// LLMConfigReport returns a stubbed LLM config report.
func (s *stubService) LLMConfigReport(_ context.Context) (string, error) {
	if s == nil {
		return "", errors.New("service unavailable")
	}
	if s.llmConfigReport == "" {
		return "LLM config", nil
	}
	return s.llmConfigReport, nil
}

// SearchGraph returns stubbed explorer search results.
func (s *stubService) SearchGraph(_ context.Context, req SearchRequest) (SearchResponse, error) {
	if s == nil {
		return SearchResponse{}, errors.New("service unavailable")
	}
	if s.searchGraphFn != nil {
		return s.searchGraphFn(req)
	}
	if s.searchFn != nil {
		results, err := s.searchFn(req)
		if err != nil {
			return SearchResponse{}, err
		}
		return SearchResponse{Results: results}, nil
	}
	return SearchResponse{}, nil
}

// SearchContext returns stubbed chat search results.
func (s *stubService) SearchContext(ctx context.Context, req SearchRequest) ([]SearchResult, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	response, err := s.SearchGraph(ctx, req)
	if err != nil {
		return nil, err
	}
	return response.Results, nil
}

// ArtifactList returns stubbed artifact explorer rows.
func (s *stubService) ArtifactList(_ context.Context, req ArtifactListRequest) (ArtifactListResponse, error) {
	if s == nil {
		return ArtifactListResponse{}, errors.New("service unavailable")
	}
	if s.artifactListFn != nil {
		return s.artifactListFn(req)
	}
	return ArtifactListResponse{}, nil
}

// ArtifactOverview returns a stubbed artifact overview payload.
func (s *stubService) ArtifactOverview(_ context.Context, req ArtifactOverviewRequest) (ArtifactOverviewResponse, error) {
	if s == nil {
		return ArtifactOverviewResponse{}, errors.New("service unavailable")
	}
	if s.artifactOverviewFn != nil {
		return s.artifactOverviewFn(req)
	}
	return ArtifactOverviewResponse{}, nil
}

// NodeFull returns a stubbed node expansion payload.
func (s *stubService) NodeFull(_ context.Context, req NodeFullRequest) (NodeFullResponse, error) {
	if s == nil {
		return NodeFullResponse{}, errors.New("service unavailable")
	}
	if s.nodeFullFn != nil {
		return s.nodeFullFn(req)
	}
	return NodeFullResponse{}, nil
}

// RefsFind returns a stubbed references payload.
func (s *stubService) RefsFind(_ context.Context, req RefsFindRequest) (RefsFindResponse, error) {
	if s == nil {
		return RefsFindResponse{}, errors.New("service unavailable")
	}
	if s.refsFindFn != nil {
		return s.refsFindFn(req)
	}
	return RefsFindResponse{}, nil
}

// GraphNav returns a stubbed graph traversal payload.
func (s *stubService) GraphNav(_ context.Context, req GraphNavRequest) (GraphNavResponse, error) {
	if s == nil {
		return GraphNavResponse{}, errors.New("service unavailable")
	}
	if s.graphNavFn != nil {
		return s.graphNavFn(req)
	}
	return GraphNavResponse{}, nil
}

// ChatCompletion returns a stubbed chat response.
func (s *stubService) ChatCompletion(_ context.Context, req ChatRequest) (string, error) {
	if s == nil {
		return "", errors.New("service unavailable")
	}
	if s.chatFn != nil {
		return s.chatFn(req)
	}
	return "hello", nil
}

// EnvPath returns the stubbed env path.
func (s *stubService) EnvPath() (string, error) {
	if s == nil {
		return "", errors.New("service unavailable")
	}
	return s.envPath, nil
}

// ReadEnvFile returns stubbed env entries.
func (s *stubService) ReadEnvFile() (map[string]string, error) {
	if s == nil {
		return nil, errors.New("service unavailable")
	}
	if s.envEntries == nil {
		return map[string]string{}, nil
	}
	return s.envEntries, nil
}

// UpsertEnvEntry records an env entry write.
func (s *stubService) UpsertEnvEntry(key, value string) error {
	if s == nil {
		return errors.New("service unavailable")
	}
	if s.upsertEnvErr != nil {
		return s.upsertEnvErr
	}
	if s.envEntries == nil {
		s.envEntries = map[string]string{}
	}
	s.envEntries[key] = value
	return nil
}

// SaveTUISettings records TUI preference updates.
func (s *stubService) SaveTUISettings(_ context.Context, patch TUISettingsPatch) error {
	if s == nil {
		return errors.New("service unavailable")
	}
	s.savedSettings = append(s.savedSettings, patch)
	if s.saveSettingsFn != nil {
		return s.saveSettingsFn(patch)
	}
	if patch.ShowHomeOnStartup != nil {
		value := *patch.ShowHomeOnStartup
		s.config.TUI.ShowHomeOnStartup = &value
	}
	if patch.ShowPrereqSetupOnStartup != nil {
		value := *patch.ShowPrereqSetupOnStartup
		s.config.TUI.ShowPrereqSetupOnStartup = &value
	}
	if patch.ShowPlannerProgress != nil {
		value := *patch.ShowPlannerProgress
		s.config.TUI.ShowPlannerProgress = &value
	}
	if patch.ConfirmAutoPorts != nil {
		value := *patch.ConfirmAutoPorts
		s.config.TUI.ConfirmAutoPorts = &value
	}
	return nil
}

// TestStubServiceExplorerSurface verifies the stub service wires the new explorer helpers.
func TestStubServiceExplorerSurface(t *testing.T) {
	t.Run("search_graph_and_context", func(t *testing.T) {
		service := &stubService{
			searchGraphFn: func(req SearchRequest) (SearchResponse, error) {
				return SearchResponse{
					GraphRefs: []string{"local"},
					Search: SearchResponseMeta{
						GraphRefs: []string{"local"},
						Sources:   []string{"keyword"},
						Limit:     3,
					},
					Results: []SearchResult{{ID: "node-1"}},
				}, nil
			},
		}
		response, err := service.SearchGraph(context.Background(), SearchRequest{GraphRefs: []string{"local"}, Query: "hello"})
		if err != nil {
			t.Fatalf("SearchGraph: %v", err)
		}
		if len(response.Results) != 1 || response.Results[0].ID != "node-1" {
			t.Fatalf("unexpected SearchGraph results: %#v", response.Results)
		}
		results, err := service.SearchContext(context.Background(), SearchRequest{GraphRefs: []string{"local"}, Query: "hello"})
		if err != nil {
			t.Fatalf("SearchContext: %v", err)
		}
		if len(results) != 1 || results[0].ID != "node-1" {
			t.Fatalf("unexpected SearchContext results: %#v", results)
		}
	})

	t.Run("explorer_helpers", func(t *testing.T) {
		service := &stubService{
			graphListFn: func() ([]GraphOption, error) {
				return []GraphOption{{Name: "local", Label: "local"}}, nil
			},
			artifactListFn: func(req ArtifactListRequest) (ArtifactListResponse, error) {
				return ArtifactListResponse{
					GraphRefs: []string{"local"},
					Count:     1,
					Artifacts: []ArtifactListItem{{GraphRef: "local", ArtifactRef: "github.com/acme/project"}},
				}, nil
			},
			artifactOverviewFn: func(req ArtifactOverviewRequest) (ArtifactOverviewResponse, error) {
				return ArtifactOverviewResponse{GraphRef: "local", ArtifactRef: req.Scope.ArtifactRef}, nil
			},
			nodeFullFn: func(req NodeFullRequest) (NodeFullResponse, error) {
				return NodeFullResponse{GraphRef: "local", NodeID: req.NodeID}, nil
			},
			refsFindFn: func(req RefsFindRequest) (RefsFindResponse, error) {
				return RefsFindResponse{GraphRef: "local", NodeID: req.NodeID}, nil
			},
			graphNavFn: func(req GraphNavRequest) (GraphNavResponse, error) {
				return GraphNavResponse{GraphRef: "local", NodeID: req.NodeID}, nil
			},
		}
		if _, err := service.GraphList(context.Background()); err != nil {
			t.Fatalf("GraphList: %v", err)
		}
		if _, err := service.ArtifactList(context.Background(), ArtifactListRequest{GraphRefs: []string{"local"}}); err != nil {
			t.Fatalf("ArtifactList: %v", err)
		}
		if _, err := service.ArtifactOverview(context.Background(), ArtifactOverviewRequest{Scope: GraphScope{GraphRefs: []string{"local"}, ArtifactRef: "github.com/acme/project"}}); err != nil {
			t.Fatalf("ArtifactOverview: %v", err)
		}
		if _, err := service.NodeFull(context.Background(), NodeFullRequest{Scope: GraphScope{GraphRefs: []string{"local"}, ArtifactRef: "github.com/acme/project"}, NodeID: "node-1"}); err != nil {
			t.Fatalf("NodeFull: %v", err)
		}
		if _, err := service.RefsFind(context.Background(), RefsFindRequest{Scope: GraphScope{GraphRefs: []string{"local"}, ArtifactRef: "github.com/acme/project"}, NodeID: "node-1"}); err != nil {
			t.Fatalf("RefsFind: %v", err)
		}
		if _, err := service.GraphNav(context.Background(), GraphNavRequest{Scope: GraphScope{GraphRefs: []string{"local"}, ArtifactRef: "github.com/acme/project"}, NodeID: "node-1"}); err != nil {
			t.Fatalf("GraphNav: %v", err)
		}
	})
}
