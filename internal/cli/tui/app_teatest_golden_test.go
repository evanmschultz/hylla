// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"strings"
	"testing"
	"time"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/x/exp/golden"
	"github.com/charmbracelet/x/exp/teatest"
)

const (
	// goldenWaitDuration bounds render polling for deterministic teatest snapshots.
	goldenWaitDuration = 2 * time.Second
	// goldenCheckInterval controls render polling cadence for snapshot readiness.
	goldenCheckInterval = 20 * time.Millisecond
)

// TestAppGolden_StartupHomeModal snapshots the startup home modal rendering.
func TestAppGolden_StartupHomeModal(t *testing.T) {
	t.Parallel()
	app := newGoldenTestApp(t)
	assertAppGoldenSnapshot(t, app, "enter select  •  esc cancel")
}

// TestAppGolden_WorkspaceNoChats snapshots the workspace view before any chats exist.
func TestAppGolden_WorkspaceNoChats(t *testing.T) {
	t.Parallel()
	app := newGoldenTestApp(t)
	app = applyAppMsg(t, app, modalResultMsg{ID: modalIDHomeMenu, Confirmed: false})
	assertAppGoldenSnapshot(t, app, "Explorer")
}

// TestAppGolden_WorkspaceProcessLogs snapshots the workspace process-log viewport.
func TestAppGolden_WorkspaceProcessLogs(t *testing.T) {
	t.Parallel()
	app := newGoldenTestApp(t)
	app = applyAppMsg(t, app, modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenStatus})
	assertAppGoldenSnapshot(t, app, "mcp http request")
}

// TestAppGolden_WorkspaceProcessLogsIngest snapshots compact ingest process logs in the workspace viewport.
func TestAppGolden_WorkspaceProcessLogsIngest(t *testing.T) {
	t.Parallel()
	app := newGoldenTestAppIngestLogs(t)
	app = applyAppMsg(t, app, modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenStatus})
	assertAppGoldenSnapshot(t, app, "x/ansi ansi/v0.11.6")
}

// TestAppGolden_WorkspaceInspectProcessLogs snapshots the compact ingest-process viewport.
func TestAppGolden_WorkspaceInspectProcessLogs(t *testing.T) {
	t.Parallel()
	app := newGoldenTestAppInspectLogs(t)
	app = applyAppMsg(t, app, modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenStatus})
	assertAppGoldenSnapshot(t, app, "branch copied")
}

// TestAppGolden_ManageProcessesModal snapshots the workspace manage-processes modal overlay.
func TestAppGolden_ManageProcessesModal(t *testing.T) {
	t.Parallel()
	app := newGoldenTestApp(t)
	app = applyAppMsg(t, app, modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenMCP})
	assertAppGoldenSnapshot(t, app, "Stop process: MCP mcp-1 (running)")
}

// TestAppGolden_ExplorerSettingsModal snapshots the graph explorer settings modal overlay.
func TestAppGolden_ExplorerSettingsModal(t *testing.T) {
	t.Parallel()
	app := newGoldenTestAppExplorerSettings(t)
	assertAppGoldenSnapshot(t, app, "space toggle  •  enter apply  •  esc cancel")
}

// TestAppGolden_ExplorerNavigationPane snapshots the graph explorer dependency pane layout.
func TestAppGolden_ExplorerNavigationPane(t *testing.T) {
	t.Parallel()
	app := newGoldenTestAppExplorerNavigation(t)
	assertAppGoldenSnapshot(t, app, "Client Dependencies")
}

// TestAppGolden_ExplorerArtifactList snapshots artifact browser row metadata.
func TestAppGolden_ExplorerArtifactList(t *testing.T) {
	t.Parallel()
	app := newGoldenTestAppExplorerArtifacts(t)
	assertAppGoldenSnapshot(t, app, "acme/project@main")
}

// TestAppGolden_ExplorerScopePane snapshots structural scope rows without summary leakage.
func TestAppGolden_ExplorerScopePane(t *testing.T) {
	t.Parallel()
	app := newGoldenTestAppExplorerScope(t)
	assertAppGoldenSnapshot(t, app, "snapshot 2")
}

// TestAppGolden_ManageProcessesModal_NoProcesses snapshots process management when no rows exist.
func TestAppGolden_ManageProcessesModal_NoProcesses(t *testing.T) {
	t.Parallel()
	app := newGoldenTestAppNoProcesses(t)
	app = applyAppMsg(t, app, modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenMCP})
	assertAppGoldenSnapshot(t, app, "enter select  •  esc cancel")
}

// TestAppGolden_UpdateScreen snapshots the full-screen ingested-source update picker.
func TestAppGolden_UpdateScreen(t *testing.T) {
	t.Parallel()
	app := newGoldenTestAppUpdateScreen(t)
	app = applyAppMsg(t, app, modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenUpdate})
	assertAppGoldenSnapshot(t, app, "Update ingested data")
}

// TestAppGolden_UpdateProcessLogs snapshots the workspace process-log view reached from update confirmation.
func TestAppGolden_UpdateProcessLogs(t *testing.T) {
	t.Parallel()
	app := newGoldenTestAppUpdateProcessLogs(t)
	app = applyAppMsg(t, app, modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenUpdate})
	app = applyAppMsg(t, app, tea.KeyMsg{Type: tea.KeyEnter})
	app = applyAppMsg(t, app, tea.KeyMsg{Type: tea.KeyEnter})
	assertAppGoldenSnapshot(t, app, "update run completed")
}

// newGoldenTestApp constructs one deterministic app instance for golden snapshots.
func newGoldenTestApp(t *testing.T) *App {
	t.Helper()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{
			ID:     "mcp-1",
			Status: "running",
			Logs: &stubLogBuffer{
				content: `2026-03-13T18:43:07-07:00 INFO mcp-1: mcp http request source_id=github.com/evanmschultz/hylla method=POST path=/mcp status=200 rpc_method=tools/list id=2`,
				changed: true,
			},
		},
	}
	service.inspectInstances = []InspectInstance{
		{
			ID:     "inspect-1",
			Status: "completed",
			Logs:   &stubLogBuffer{content: "inspect logs"},
		},
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(teaWindowSizeForGolden())
	return app
}

// newGoldenTestAppInspectLogs constructs one deterministic app instance focused on inspect logs.
func newGoldenTestAppInspectLogs(t *testing.T) *App {
	t.Helper()
	service := newStubServiceForTUI(t)
	service.mcpInstances = nil
	service.inspectInstances = []InspectInstance{
		{
			ID:     "inspect-1",
			Status: "completed",
			Logs: &stubLogBuffer{
				content: strings.Join([]string{
					`2026-03-13T18:43:07-07:00 INFO inspect-1: branch copied selected_ref=v0.5.0 source=github.com/evanmschultz/hylla-fixture-go@main target=github.com/evanmschultz/hylla-fixture-go@fixture/branch-scope artifact_id=github.com/evanmschultz/hylla-fixture-go run_id=inspect-20260317T203017Z`,
					`2026-03-13T18:43:08-07:00 INFO inspect-1: enrichment progress completed=4 total=5 artifact_id=github.com/evanmschultz/hylla-fixture-go run_id=inspect-20260317T203017Z node_type=block work_id=scc:efa5`,
					`2026-03-13T18:43:09-07:00 INFO inspect-1: embedding run completed artifact_id=github.com/evanmschultz/hylla-fixture-go artifact_ref=github.com/evanmschultz/hylla-fixture-go@main run_id=inspect-20260317T203017Z embedding_calls=19 embedding_provider_type=openai embedding_model_reported=text-embedding-3-small estimated_cost_usd=0.00012764 provider_reported_cost_usd=0.00012001 usage_total_tokens=6382`,
				}, "\n"),
				changed: true,
			},
		},
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(teaWindowSizeForGolden())
	return app
}

// newGoldenTestAppNoProcesses constructs one deterministic app instance without process rows.
func newGoldenTestAppNoProcesses(t *testing.T) *App {
	t.Helper()
	service := newStubServiceForTUI(t)
	service.mcpInstances = nil
	service.inspectInstances = nil
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(teaWindowSizeForGolden())
	return app
}

// newGoldenTestAppExplorerSettings constructs one deterministic app instance with the explorer settings modal open.
func newGoldenTestAppExplorerSettings(t *testing.T) *App {
	t.Helper()
	service := newStubServiceForTUI(t)
	service.graphListFn = func() ([]GraphOption, error) {
		return []GraphOption{{Name: "local", Label: "local"}}, nil
	}
	service.artifactListFn = func(req ArtifactListRequest) (ArtifactListResponse, error) {
		return ArtifactListResponse{
			GraphRefs: req.GraphRefs,
			Artifacts: []ArtifactListItem{{
				GraphRef:    "local",
				ArtifactRef: "github.com/acme/project",
				Branch:      "main",
			}},
		}, nil
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(teaWindowSizeForGolden())
	app.modal = nil
	_, cmd := app.Update(createWorkspaceChatMsg{Kind: chatKindGraphExplorer, Custom: false})
	runAppCmd(t, app, cmd, 0)
	screen, ok := app.screen.(*chatScreen)
	if !ok || screen == nil {
		t.Fatalf("expected chat screen")
	}
	session := app.store.activeSession()
	if session == nil || session.Explorer == nil {
		t.Fatalf("expected explorer session")
	}
	app.modal = screen.newExplorerSettingsModal(session)
	if app.modal == nil {
		t.Fatalf("expected explorer settings modal")
	}
	return app
}

// newGoldenTestAppExplorerNavigation constructs one deterministic app instance with graph navigation active.
func newGoldenTestAppExplorerNavigation(t *testing.T) *App {
	t.Helper()
	service := newStubServiceForTUI(t)
	service.graphListFn = func() ([]GraphOption, error) {
		return []GraphOption{{Name: "local", Label: "local"}}, nil
	}
	service.artifactListFn = func(req ArtifactListRequest) (ArtifactListResponse, error) {
		return ArtifactListResponse{
			GraphRefs: req.GraphRefs,
			Artifacts: []ArtifactListItem{{
				GraphRef:    "local",
				ArtifactRef: "github.com/acme/project",
				Branch:      "main",
			}},
		}, nil
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(teaWindowSizeForGolden())
	app.modal = nil
	_, cmd := app.Update(createWorkspaceChatMsg{Kind: chatKindGraphExplorer, Custom: false})
	runAppCmd(t, app, cmd, 0)
	session := app.store.activeSession()
	if session == nil || session.Explorer == nil {
		t.Fatalf("expected explorer session")
	}
	root := graphExplorerNodeItem{
		graphRef:    "local",
		id:          "github.com/acme/project/pkg/Client",
		artifactRef: "github.com/acme/project",
		branch:      "main",
		blockKind:   "struct",
		label:       "Client",
	}
	session.Explorer.enterGraphNavigation(GraphNavResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		NodeID:         root.id,
		Direction:      "outbound",
		Edge:           "code.depends_on",
		TraversalScope: "artifact",
		Depth:          1,
		Limit:          25,
		Results: []GraphNavItem{
			{ID: root.id, ArtifactRef: "github.com/acme/project", Branch: "main", BlockKind: "struct", TailSymbol: "Client", Visibility: "public", Internal: true},
			{ID: "github.com/acme/project/pkg/NewClient", ArtifactRef: "github.com/acme/project", Branch: "main", BlockKind: "func", TailSymbol: "NewClient", Visibility: "public", Internal: true},
			{ID: "github.com/acme/project/pkg/Client.Embed", ArtifactRef: "github.com/acme/project", Branch: "main", ParentID: root.id, BlockKind: "method", TailSymbol: "Client.Embed", Visibility: "public", Internal: true},
			{ID: "github.com/acme/project/pkg/Client.Summarize", ArtifactRef: "github.com/acme/project", Branch: "main", ParentID: root.id, BlockKind: "method", TailSymbol: "Client.Summarize", Visibility: "public", Internal: true},
		},
	}, root)
	session.Explorer.setNodeFull(NodeFullResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		NodeID:         "github.com/acme/project/pkg/NewClient",
		TraversalScope: "artifact",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"node": []map[string]any{{
					"id":             "github.com/acme/project/pkg/NewClient",
					"artifact_ref":   "github.com/acme/project",
					"branch":         "main",
					"file_path":      "pkg/client.go",
					"block_kind":     "func",
					"summary":        "Constructs a composite client from the provided interfaces.",
					"docstring":      "NewClient wires the summarizer and embedder into a client.",
					"content":        "func NewClient(...) *Client { return &Client{} }",
					"visibility":     "public",
					"snapshot_start": 2,
				}},
			},
		}),
	})
	session.Explorer.refreshDetailFromSelection()
	return app
}

// newGoldenTestAppExplorerArtifacts constructs one deterministic explorer artifact browser with populated rows.
func newGoldenTestAppExplorerArtifacts(t *testing.T) *App {
	t.Helper()
	service := newStubServiceForTUI(t)
	service.graphListFn = func() ([]GraphOption, error) {
		return []GraphOption{{Name: "local", Label: "local"}}, nil
	}
	service.artifactListFn = func(req ArtifactListRequest) (ArtifactListResponse, error) {
		return ArtifactListResponse{
			GraphRefs: req.GraphRefs,
			Artifacts: []ArtifactListItem{
				{
					GraphRef:         "local",
					ArtifactRef:      "github.com/acme/project@main",
					Branch:           "main",
					EnrichmentMode:   "full_enrichment",
					EnrichmentStatus: "complete",
					LatestTag:        "v1.2.3",
					LatestRelease:    "v1.2.3",
					SummaryAvailable: true,
					CurrentSnapshot:  2,
					IngestSnapshot:   2,
				},
			},
		}, nil
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(teaWindowSizeForGolden())
	app.modal = nil
	_, cmd := app.Update(createWorkspaceChatMsg{Kind: chatKindGraphExplorer, Custom: false})
	runAppCmd(t, app, cmd, 0)
	return app
}

// newGoldenTestAppExplorerScope constructs one deterministic structural scope with project snapshots selected.
func newGoldenTestAppExplorerScope(t *testing.T) *App {
	t.Helper()
	service := newStubServiceForTUI(t)
	service.graphListFn = func() ([]GraphOption, error) {
		return []GraphOption{{Name: "local", Label: "local"}}, nil
	}
	service.artifactListFn = func(req ArtifactListRequest) (ArtifactListResponse, error) {
		return ArtifactListResponse{
			GraphRefs: req.GraphRefs,
			Artifacts: []ArtifactListItem{{
				GraphRef:    "local",
				ArtifactRef: "github.com/acme/project",
				Branch:      "main",
			}},
		}, nil
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(teaWindowSizeForGolden())
	app.modal = nil
	_, cmd := app.Update(createWorkspaceChatMsg{Kind: chatKindGraphExplorer, Custom: false})
	runAppCmd(t, app, cmd, 0)
	session := app.store.activeSession()
	if session == nil || session.Explorer == nil {
		t.Fatalf("expected explorer session")
	}
	session.Explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Snapshot:    2,
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"metadata": []map[string]any{{
					"artifact_ref": "github.com/acme/project",
				}},
				"projects": []map[string]any{
					{
						"id":             "project:github.com/acme/project",
						"artifact_ref":   "github.com/acme/project",
						"branch":         "main",
						"snapshot_start": 2,
						"block_kind":     "project",
						"summary":        "Repository summary should not leak into the row.",
					},
					{
						"id":             "project:github.com/acme/project",
						"artifact_ref":   "github.com/acme/project",
						"branch":         "main",
						"snapshot_start": 1,
						"block_kind":     "project",
						"summary":        "Older repository summary should also stay out of the row.",
					},
				},
			},
		}),
	})
	if !session.Explorer.restoreSelection(explorerNodeCacheKey("local", "github.com/acme/project", "main", "project:github.com/acme/project", 2)) {
		t.Fatalf("expected project snapshot selection")
	}
	session.Explorer.refreshDetailFromSelection()
	return app
}

// newGoldenTestAppIngestLogs constructs one deterministic app instance with only an ingest process row.
func newGoldenTestAppIngestLogs(t *testing.T) *App {
	t.Helper()
	service := newStubServiceForTUI(t)
	service.mcpInstances = nil
	service.inspectInstances = []InspectInstance{
		{
			ID:              "inspect-1",
			Title:           "Update github.com/charmbracelet/x/ansi@main",
			StartedAt:       time.Date(2026, time.April, 11, 10, 0, 0, 0, time.UTC),
			UpdatedAt:       time.Date(2026, time.April, 11, 10, 5, 0, 0, time.UTC),
			Status:          "running • enrichment",
			State:           "running",
			Progress:        13,
			Total:           19,
			ProgressMessage: "enrichment",
			Logs: &stubLogBuffer{
				content: `2026-03-13T18:43:07-07:00 INFO inspect-1: branch copied selected_ref=ansi/v0.11.6 source=github.com/charmbracelet/x/ansi@main target=github.com/charmbracelet/x/ansi@feature/very-long-branch-name source_id=github.com/charmbracelet/x artifact_id=github.com/charmbracelet/x/ansi run_id=inspect-20260317T203017Z`,
				changed: true,
			},
		},
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(teaWindowSizeForGolden())
	return app
}

// newGoldenTestAppUpdateScreen constructs one deterministic app instance for the update picker snapshot.
func newGoldenTestAppUpdateScreen(t *testing.T) *App {
	t.Helper()
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{
				TargetID:        "github.com/acme/project@main",
				Display:         "acme/project@main",
				Branch:          "main",
				Mode:            "floating_branch",
				ActionClass:     "structural_update",
				Reason:          "structural update",
				RequestedRef:    "main",
				TargetCommit:    "abc1234567890def",
				Selectable:      true,
				ArtifactRefs:    []string{"github.com/acme/project@main"},
				ActionableCount: 1,
				LineageCount:    1,
			},
			{
				TargetID:     "github.com/acme/project@release",
				Display:      "acme/project@release",
				Branch:       "release",
				Mode:         "stable_release",
				ActionClass:  "no-op",
				Reason:       "pinned policy",
				RequestedRef: "v1.2.3",
				TargetCommit: "def1234567890abc",
				Selectable:   false,
				LineageCount: 1,
			},
		}, nil
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(teaWindowSizeForGolden())
	return app
}

// newGoldenTestAppUpdateProcessLogs constructs one deterministic app instance for the update confirm -> process-log handoff snapshot.
func newGoldenTestAppUpdateProcessLogs(t *testing.T) *App {
	t.Helper()
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{
				TargetID:        "github.com/acme/project@main",
				Display:         "acme/project@main",
				Branch:          "main",
				Mode:            "floating_branch",
				ActionClass:     "structural_update",
				Reason:          "structural update",
				RequestedRef:    "main",
				TargetCommit:    "abc1234567890def",
				Selectable:      true,
				ArtifactRefs:    []string{"github.com/acme/project@main"},
				ActionableCount: 1,
				LineageCount:    1,
			},
		}, nil
	}
	service.startUpdateArtifactsFn = func(req UpdateArtifactsRequest) (*InspectInstance, error) {
		if len(req.TargetIDs) != 1 || req.TargetIDs[0] != "github.com/acme/project@main" {
			t.Fatalf("unexpected update request: %#v", req)
		}
		instance := InspectInstance{
			ID:     "inspect-update-1",
			Title:  "Update github.com/acme/project@main",
			Status: "completed",
			Logs: &stubLogBuffer{
				content: strings.Join([]string{
					`2026-03-13T18:43:07-07:00 INFO inspect-update-1: update run starting targets=1`,
					`2026-03-13T18:43:08-07:00 INFO inspect-update-1: executing artifact update artifact_ref=github.com/acme/project@main action=structural_update ref=main`,
					`2026-03-13T18:43:09-07:00 INFO inspect-update-1: update run completed targets=1`,
				}, "\n"),
				changed: true,
			},
		}
		service.inspectInstances = []InspectInstance{instance}
		return &instance, nil
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(teaWindowSizeForGolden())
	return app
}

// applyAppMsg routes one message through App.Update and applies resulting commands.
func applyAppMsg(t *testing.T, app *App, msg tea.Msg) *App {
	t.Helper()
	model, cmd := app.Update(msg)
	nextApp, ok := model.(*App)
	if !ok || nextApp == nil {
		t.Fatalf("Update model = %T, want *App", model)
	}
	runAppCmd(t, nextApp, cmd, 0)
	return nextApp
}

// teaWindowSizeForGolden returns the fixed terminal size used by golden tests.
func teaWindowSizeForGolden() tea.WindowSizeMsg {
	return tea.WindowSizeMsg{
		Width:  teatestWidth,
		Height: teatestHeight,
	}
}

// assertAppGoldenSnapshot runs one app model under teatest and asserts its final view.
func assertAppGoldenSnapshot(t *testing.T, app *App, waitFor string) {
	t.Helper()
	tm := newTeatestModel(t, app)
	snapshot := ""
	previousStable := ""
	stableFrames := 0
	teatest.WaitFor(
		t,
		tm.Output(),
		func(out []byte) bool {
			rendered := string(out)
			if !strings.Contains(rendered, waitFor) {
				previousStable = ""
				stableFrames = 0
				return false
			}
			normalized := normalizeGoldenView(rendered)
			if normalized != previousStable {
				previousStable = normalized
				stableFrames = 1
				return false
			}
			stableFrames++
			snapshot = rendered
			return stableFrames >= 2
		},
		teatest.WithDuration(goldenWaitDuration),
		teatest.WithCheckInterval(goldenCheckInterval),
	)
	if strings.TrimSpace(snapshot) == "" {
		t.Fatalf("snapshot output was empty")
	}
	if err := tm.Quit(); err != nil {
		t.Fatalf("Quit: %v", err)
	}
	golden.RequireEqual(t, normalizeGoldenView(snapshot))
}

// normalizeGoldenView removes ANSI control sequences and normalizes leading/trailing blank lines.
func normalizeGoldenView(view string) string {
	normalized := stripANSI(view)
	normalized = strings.ReplaceAll(normalized, "\r\n", "\n")
	normalized = strings.ReplaceAll(normalized, "\r", "")
	normalized = trimLeadingWhitespaceLines(normalized)
	normalized = trimTrailingWhitespaceLines(normalized)
	return strings.TrimRight(normalized, "\n") + "\n"
}
