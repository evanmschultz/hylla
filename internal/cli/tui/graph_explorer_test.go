// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"encoding/json"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/charmbracelet/bubbles/list"
	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/lipgloss"
	"github.com/charmbracelet/x/ansi"
)

// explorerTestRawMessage marshals arbitrary fixture data into one raw JSON payload for explorer tests.
func explorerTestRawMessage(tb testing.TB, value any) json.RawMessage {
	tb.Helper()
	raw, err := json.Marshal(value)
	if err != nil {
		tb.Fatalf("json.Marshal: %v", err)
	}
	return json.RawMessage(raw)
}

// TestNewGraphExplorerState_DefaultSearchGraphWide verifies fresh explorer sessions start in a legal graph-wide search mode.
func TestNewGraphExplorerState_DefaultSearchGraphWide(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")

	req, err := explorer.searchRequest("needle")
	if err != nil {
		t.Fatalf("searchRequest: %v", err)
	}
	if explorer.searchMode != graphExplorerSearchKeyword {
		t.Fatalf("searchMode = %q, want %q", explorer.searchMode, graphExplorerSearchKeyword)
	}
	if req.ArtifactRef != "" {
		t.Fatalf("ArtifactRef = %q, want empty graph-wide search", req.ArtifactRef)
	}
	if req.Snapshot != 0 {
		t.Fatalf("Snapshot = %d, want zero for latest/current search", req.Snapshot)
	}
	if len(req.SearchTypes) != 1 || req.SearchTypes[0] != "keyword" {
		t.Fatalf("SearchTypes = %#v, want keyword only", req.SearchTypes)
	}
	for _, field := range req.Fields {
		if field == "summary" {
			t.Fatalf("Fields = %#v, did not expect summary in graph-wide default search", req.Fields)
		}
	}
}

// TestGraphExplorerSearchRequest_ArtifactScopedVectorUsesSelection verifies vector search adopts the selected artifact scope when one row is selected.
func TestGraphExplorerSearchRequest_ArtifactScopedVectorUsesSelection(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.setArtifacts(ArtifactListResponse{
		Artifacts: []ArtifactListItem{{
			GraphRef:        "local",
			ArtifactRef:     "github.com/acme/project",
			Branch:          "main",
			CurrentSnapshot: 5,
		}},
	})
	explorer.cycleSearchMode()

	req, err := explorer.searchRequest("vector phrase")
	if err != nil {
		t.Fatalf("searchRequest: %v", err)
	}
	if explorer.searchMode != graphExplorerSearchVector {
		t.Fatalf("searchMode = %q, want %q", explorer.searchMode, graphExplorerSearchVector)
	}
	if req.ArtifactRef != "github.com/acme/project" {
		t.Fatalf("ArtifactRef = %q, want selected artifact scope", req.ArtifactRef)
	}
	if req.Branch != "main" {
		t.Fatalf("Branch = %q, want main", req.Branch)
	}
	if req.Snapshot != 5 {
		t.Fatalf("Snapshot = %d, want selected artifact current snapshot", req.Snapshot)
	}
	if len(req.SearchTypes) != 1 || req.SearchTypes[0] != "vector" {
		t.Fatalf("SearchTypes = %#v, want vector only", req.SearchTypes)
	}
}

// TestGraphExplorerSearchRequest_InheritsLineageSnapshot verifies historical explorer sessions pin search to the active lineage snapshot.
func TestGraphExplorerSearchRequest_InheritsLineageSnapshot(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.lineageSnapshot = 7

	req, err := explorer.searchRequest("needle")
	if err != nil {
		t.Fatalf("searchRequest: %v", err)
	}
	if req.Snapshot != 7 {
		t.Fatalf("Snapshot = %d, want 7", req.Snapshot)
	}
}

// TestGraphExplorerSearchRequest_VectorWithoutArtifactFails verifies artifact-scoped search rejects missing artifact context.
func TestGraphExplorerSearchRequest_VectorWithoutArtifactFails(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.searchMode = graphExplorerSearchVector

	_, err := explorer.searchRequest("vector phrase")
	if err == nil {
		t.Fatalf("expected missing artifact scope error")
	}
	if !strings.Contains(err.Error(), "select or pin an artifact") {
		t.Fatalf("error = %q, want artifact-scope guidance", err.Error())
	}
}

// TestGraphExplorerArtifactItem_TitlePreservesCanonicalRef verifies artifact list rows do not duplicate branch suffixes already present in canonical refs.
func TestGraphExplorerArtifactItem_TitlePreservesCanonicalRef(t *testing.T) {
	t.Parallel()

	item := graphExplorerArtifactItem{artifact: ArtifactListItem{
		GraphRef:         "local",
		ArtifactRef:      "charm.land/fang/v2@main",
		Branch:           "main",
		LatestTag:        "v2.0.0",
		EnrichmentMode:   "full_enrichment",
		EnrichmentStatus: "failed",
	}}
	if got := item.Title(); got != "charm.land/fang/v2@main" {
		t.Fatalf("Title() = %q, want canonical artifact ref", got)
	}
	if got := item.Description(); !strings.Contains(got, "full") || !strings.Contains(got, "failed") {
		t.Fatalf("Description() = %q, want mode and status labels", got)
	}
	if got := item.Description(); strings.Contains(got, "local") || strings.Contains(got, "tag") {
		t.Fatalf("Description() = %q, want graph and tag metadata omitted", got)
	}
}

// TestGraphExplorerArtifactItem_TitleTrimsGitHubHost verifies GitHub artifact rows hide the redundant host prefix.
func TestGraphExplorerArtifactItem_TitleTrimsGitHubHost(t *testing.T) {
	t.Parallel()

	item := graphExplorerArtifactItem{artifact: ArtifactListItem{
		ArtifactRef: "github.com/acme/project@main",
		Branch:      "main",
	}}
	if got := item.Title(); got != "acme/project@main" {
		t.Fatalf("Title() = %q, want %q", got, "acme/project@main")
	}
}

// TestGraphExplorerState_ArtifactLabelsPreserveCanonicalRef verifies selected and pinned scope labels do not append a second branch suffix.
func TestGraphExplorerState_ArtifactLabelsPreserveCanonicalRef(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.setArtifacts(ArtifactListResponse{
		Artifacts: []ArtifactListItem{{
			GraphRef:    "local",
			ArtifactRef: "charm.land/fang/v2@main",
			Branch:      "main",
		}},
	})
	item, ok := explorer.selectedArtifact()
	if !ok {
		t.Fatalf("expected selected artifact row")
	}
	if got := explorer.currentArtifactLabel(); got != "charm.land/fang/v2@main" {
		t.Fatalf("currentArtifactLabel() = %q, want canonical artifact ref", got)
	}
	explorer.pinArtifact(item)
	if got := explorer.artifactPinLabel(); got != "charm.land/fang/v2@main" {
		t.Fatalf("artifactPinLabel() = %q, want canonical artifact ref", got)
	}
}

// TestRenderExplorerArtifactSummary_TrimsGitHubHost verifies artifact detail does not leak the redundant GitHub host prefix.
func TestRenderExplorerArtifactSummary_TrimsGitHubHost(t *testing.T) {
	t.Parallel()

	body := renderExplorerArtifactSummary(ArtifactListItem{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project@main",
		Branch:      "main",
	}, false, "")
	if strings.Contains(body, "github.com/acme/project@main") {
		t.Fatalf("expected trimmed artifact label, got %q", body)
	}
	if !strings.Contains(body, "acme/project@main") {
		t.Fatalf("expected trimmed artifact label in summary, got %q", body)
	}
}

// TestGraphExplorerSetNodeFull_RendersMarkdownCode verifies node detail renders fenced code and relation tables into the viewport.
func TestGraphExplorerSetNodeFull_RendersMarkdownCode(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 24)
	explorer.setNodeFull(NodeFullResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		NodeID:         "node-1",
		TraversalScope: "artifact",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"node": []map[string]any{{
					"id":           "node-1",
					"artifact_ref": "github.com/acme/project",
					"branch":       "main",
					"file_path":    "main.go",
					"block_kind":   "function",
					"summary":      "Handles explorer rendering.",
					"docstring":    "Render the selected node.",
					"content":      "func render() {\n\tfmt.Println(\"hi\")\n}",
					"callers": []map[string]any{{
						"id":           "node-2",
						"artifact_ref": "github.com/acme/project",
						"file_path":    "caller.go",
						"block_kind":   "function",
					}},
				}},
			},
		}),
	})

	if !strings.Contains(explorer.detailText, "Handles explorer rendering.") {
		t.Fatalf("expected summary in detail markdown, got %q", explorer.detailText)
	}
	if !strings.Contains(explorer.detailText, "```go") || !strings.Contains(explorer.detailText, "fmt.Println(\"hi\")") {
		t.Fatalf("expected fenced code block in detail markdown, got %q", explorer.detailText)
	}
	if !strings.Contains(explorer.detailText, "caller.go") {
		t.Fatalf("expected relation table rows in detail markdown, got %q", explorer.detailText)
	}

	view := ansi.Strip(explorer.detail.View())
	if !strings.Contains(view, "Node detail") {
		t.Fatalf("expected rendered inspector heading in detail view, got %q", view)
	}
}

// TestChatScreen_ExplorerSlashFocusesInput verifies slash moves explorer focus into the footer search composer.
func TestChatScreen_ExplorerSlashFocusesInput(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	store := newChatStore()
	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.setArtifacts(ArtifactListResponse{
		Artifacts: []ArtifactListItem{{
			GraphRef:    "local",
			ArtifactRef: "github.com/acme/project",
			Branch:      "main",
		}},
	})
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)
	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune{'/'}})

	if screen.focus != chatFocusInput {
		t.Fatalf("focus = %v, want %v", screen.focus, chatFocusInput)
	}
	screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune{'a'}})
	if got := screen.textarea.Value(); got != "a" {
		t.Fatalf("textarea value = %q, want %q", got, "a")
	}
}

// TestChatScreen_RequestExplorerRefresh_StructurePreservesSelection verifies in-place explorer refresh reloads overview data without bouncing the structural selection.
func TestChatScreen_RequestExplorerRefresh_StructurePreservesSelection(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	overviewCalls := 0
	overview := ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"metadata": []map[string]any{{
					"artifact_ref": "github.com/acme/project",
					"project_snapshots": []map[string]any{
						{
							"id":            "project:github.com/acme/project@v2",
							"artifact_ref":  "github.com/acme/project",
							"branch":        "main",
							"version_start": 2,
							"latest_commit": "def5678",
						},
						{
							"id":            "project:github.com/acme/project@v1",
							"artifact_ref":  "github.com/acme/project",
							"branch":        "main",
							"version_start": 1,
							"latest_commit": "abc1234",
						},
					},
				}},
			},
		}),
	}
	service.artifactOverviewFn = func(req ArtifactOverviewRequest) (ArtifactOverviewResponse, error) {
		overviewCalls++
		return overview, nil
	}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.setOverview(overview)
	if !explorer.descendRepoRoot() {
		t.Fatalf("expected descendRepoRoot to enter project snapshots")
	}
	explorer.list.Select(1)
	selectionKey := explorer.currentSelectionKey()

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	cmd := screen.requestExplorerRefresh(store.activeSession())
	if cmd == nil {
		t.Fatalf("expected refresh command")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if overviewCalls != 1 {
		t.Fatalf("artifact overview calls = %d, want 1", overviewCalls)
	}
	if got := store.activeSession().Explorer.currentSelectionKey(); got != selectionKey {
		t.Fatalf("selection key after refresh = %q, want %q", got, selectionKey)
	}
	if store.activeSession().Explorer.listMode != graphExplorerListStructure {
		t.Fatalf("listMode = %q, want structure", store.activeSession().Explorer.listMode)
	}
	if screen.focus != chatFocusExplorerList {
		t.Fatalf("focus = %v, want explorer list", screen.focus)
	}
}

// TestChatScreen_RequestExplorerRefresh_StructureDoesNotGrowHistory verifies in-place structural refresh replaces the current frontier without creating synthetic back-stack entries.
func TestChatScreen_RequestExplorerRefresh_StructureDoesNotGrowHistory(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.graphNavFn = func(req GraphNavRequest) (GraphNavResponse, error) {
		return GraphNavResponse{
			GraphRef:       firstGraphRef(req.Scope.GraphRefs),
			ArtifactRef:    req.Scope.ArtifactRef,
			Branch:         req.Scope.Branch,
			NodeID:         req.NodeID,
			Edge:           req.Edge,
			Direction:      req.Direction,
			TraversalScope: req.TraversalScope,
			Depth:          req.Depth,
			Response:       explorerTestRawMessage(t, map[string]any{"data": map[string]any{"node": []map[string]any{}}}),
			Results: []GraphNavItem{{
				ID:          "github.com/acme/project/app/service",
				ArtifactRef: "github.com/acme/project@main",
				Branch:      "main",
				BlockKind:   "func",
				FilePath:    "app/service.go",
			}},
		}, nil
	}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"projects": []map[string]any{{
					"id":           "project:github.com/acme/project",
					"artifact_ref": "github.com/acme/project",
					"branch":       "main",
					"block_kind":   "project",
				}},
			},
		}),
	})
	project, ok := explorer.selectedNode()
	if !ok {
		t.Fatalf("expected selected project row")
	}
	explorer.setStructureNavigation(GraphNavResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		NodeID:      project.id,
		Results: []GraphNavItem{{
			ID:          "github.com/acme/project/app",
			ArtifactRef: "github.com/acme/project@main",
			Branch:      "main",
			BlockKind:   "package",
		}},
	}, "outbound", project, false)
	if got := len(explorer.structureHistory); got != 1 {
		t.Fatalf("initial structure history = %d, want 1", got)
	}

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)
	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	cmd := screen.requestExplorerRefresh(store.activeSession())
	if cmd == nil {
		t.Fatalf("expected refresh command")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if got := len(store.activeSession().Explorer.structureHistory); got != 1 {
		t.Fatalf("structure history after refresh = %d, want 1", got)
	}
}

// TestChatScreen_HandleExplorerKey_StructureRootBackSelectsRepoMetadata verifies "[" returns from a root project snapshot row to the repo metadata row before leaving overview.
func TestChatScreen_HandleExplorerKey_StructureRootBackSelectsRepoMetadata(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	store := newChatStore()
	explorer := newGraphExplorerState([]string{"local"}, "local")
	overview := ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"metadata": []map[string]any{{
					"artifact_ref": "github.com/acme/project",
					"project_snapshots": []map[string]any{
						{
							"id":                 "project:github.com/acme/project",
							"artifact_ref":       "github.com/acme/project",
							"branch":             "main",
							"snapshot_start":     2,
							"version_semver_str": "v1.2.0",
						},
					},
				}},
			},
		}),
	}
	explorer.setOverview(overview)
	if !explorer.descendRepoRoot() {
		t.Fatalf("expected repo descend to select first project snapshot")
	}
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	cmd, handled := screen.handleExplorerKey(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune{'['}})
	if !handled {
		t.Fatalf("expected [ to be handled at the root project snapshot row")
	}
	if cmd != nil {
		t.Fatalf("expected local selection restore, got async command")
	}
	item, ok := store.activeSession().Explorer.selectedNode()
	if !ok {
		t.Fatalf("expected selected node after root back")
	}
	if item.nodeType != explorerNodeTypeRepo {
		t.Fatalf("selected node type = %q, want repo metadata row", item.nodeType)
	}
}

// TestChatScreen_HandleExplorerKey_StructureRootBackSelectsRepoMetadata_FromPackageFallback verifies root-level "[" still restores the repo metadata row when overview falls back directly to packages.
func TestChatScreen_HandleExplorerKey_StructureRootBackSelectsRepoMetadata_FromPackageFallback(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	store := newChatStore()
	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"metadata": []map[string]any{{
					"artifact_ref": "github.com/acme/project",
				}},
				"packages": []map[string]any{{
					"id": "github.com/acme/project/pkg/service",
				}},
			},
		}),
	})
	if !explorer.restoreSelection(explorerNodeCacheKey("local", "github.com/acme/project", "main", "github.com/acme/project/pkg/service", 0)) {
		t.Fatalf("expected package fallback row selection")
	}
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	cmd, handled := screen.handleExplorerKey(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune{'['}})
	if !handled {
		t.Fatalf("expected [ to be handled at the root package fallback row")
	}
	if cmd != nil {
		t.Fatalf("expected local selection restore, got async command")
	}
	item, ok := store.activeSession().Explorer.selectedNode()
	if !ok {
		t.Fatalf("expected selected node after root back")
	}
	if item.nodeType != explorerNodeTypeRepo {
		t.Fatalf("selected node type = %q, want repo metadata row", item.nodeType)
	}
}

// TestChatScreen_PollInspectCompletionForExplorerRefresh_DetectsTerminalTransition verifies completed ingest runs trigger one explorer refresh edge.
func TestChatScreen_PollInspectCompletionForExplorerRefresh_DetectsTerminalTransition(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.inspectInstances = []InspectInstance{{ID: "inspect-01", State: "running", Status: "running"}}

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: newGraphExplorerState([]string{"local"}, "local"),
		Viewport: defaultViewport(),
	})
	screen := newChatScreen(service, store).(*chatScreen)

	if screen.pollInspectCompletionForExplorerRefresh() {
		t.Fatalf("expected initial poll not to trigger refresh")
	}
	service.inspectInstances = []InspectInstance{{ID: "inspect-01", State: "completed", Status: "completed"}}
	if !screen.pollInspectCompletionForExplorerRefresh() {
		t.Fatalf("expected terminal transition to trigger refresh")
	}
	if screen.pollInspectCompletionForExplorerRefresh() {
		t.Fatalf("expected stable terminal state not to retrigger refresh")
	}
}

// TestChatScreen_PollInspectCompletionForExplorerRefresh_MatchesArtifact verifies background refresh only fires for the artifact currently shown in explorer detail modes.
func TestChatScreen_PollInspectCompletionForExplorerRefresh_MatchesArtifact(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.inspectInstances = []InspectInstance{{ID: "inspect-01", State: "running", Status: "running", ArtifactRef: "github.com/acme/other@main"}}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"projects": []map[string]any{{
					"id":           "project:github.com/acme/project",
					"artifact_ref": "github.com/acme/project",
					"branch":       "main",
					"block_kind":   "project",
				}},
			},
		}),
	})

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	screen := newChatScreen(service, store).(*chatScreen)

	if screen.pollInspectCompletionForExplorerRefresh() {
		t.Fatalf("expected initial poll not to trigger refresh")
	}
	service.inspectInstances = []InspectInstance{{ID: "inspect-01", State: "completed", Status: "completed", ArtifactRef: "github.com/acme/other@main"}}
	if screen.pollInspectCompletionForExplorerRefresh() {
		t.Fatalf("expected unrelated artifact completion not to refresh current explorer")
	}
	service.inspectInstances = []InspectInstance{{ID: "inspect-01", State: "completed", Status: "completed", ArtifactRef: "github.com/acme/project@main"}}
	if !screen.pollInspectCompletionForExplorerRefresh() {
		t.Fatalf("expected matching artifact completion to refresh current explorer")
	}
}

// TestChatScreen_LogTickQueuesExplorerRefreshUntilPendingClears verifies terminal inspect transitions queue one refresh when the explorer is already busy.
func TestChatScreen_LogTickQueuesExplorerRefreshUntilPendingClears(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	overviewCalls := 0
	service.artifactOverviewFn = func(req ArtifactOverviewRequest) (ArtifactOverviewResponse, error) {
		overviewCalls++
		return ArtifactOverviewResponse{
			GraphRef:    "local",
			ArtifactRef: "github.com/acme/project",
			Branch:      "main",
			Response: explorerTestRawMessage(t, map[string]any{
				"data": map[string]any{
					"projects": []map[string]any{{
						"id":           "project:github.com/acme/project",
						"artifact_ref": "github.com/acme/project",
						"branch":       "main",
						"block_kind":   "project",
					}},
				},
			}),
		}, nil
	}
	service.inspectInstances = []InspectInstance{{ID: "inspect-01", State: "running", Status: "running"}}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"projects": []map[string]any{{
					"id":           "project:github.com/acme/project",
					"artifact_ref": "github.com/acme/project",
					"branch":       "main",
					"block_kind":   "project",
				}},
			},
		}),
	})

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
		Pending:  true,
	})
	store.setActive(0)
	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)

	if refresh := screen.pollInspectCompletionForExplorerRefresh(); refresh {
		t.Fatalf("expected initial running state not to request refresh")
	}
	service.inspectInstances = []InspectInstance{{ID: "inspect-01", State: "completed", Status: "completed"}}

	_, cmd := screen.Update(logTickMsg(time.Now()))
	if cmd == nil {
		t.Fatalf("expected log tick batch")
	}
	if !store.activeSession().ExplorerRefreshQueued {
		t.Fatalf("expected refresh to queue while explorer request is pending")
	}
	if overviewCalls != 0 {
		t.Fatalf("artifact overview calls while pending = %d, want 0", overviewCalls)
	}

	store.activeSession().Pending = false
	processCmdMsg(t, screen, cmd(), 0)

	if got := overviewCalls; got != 1 {
		t.Fatalf("artifact overview calls after pending cleared = %d, want 1", got)
	}
	if store.activeSession().ExplorerRefreshQueued {
		t.Fatalf("expected queued refresh to clear after issuing request")
	}
}

// TestChatScreen_CloseChatByID_IgnoresExplorer verifies the singleton explorer cannot be closed from generic chat management paths.
func TestChatScreen_CloseChatByID_IgnoresExplorer(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	store := newChatStore()
	store.add(&chatSession{
		ID:       graphExplorerSessionID,
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: newGraphExplorerState([]string{"local"}, "local"),
		Viewport: defaultViewport(),
	})
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Kind:     chatKindGraph,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.closeChatByID(graphExplorerSessionID)

	if store.sessionByID(graphExplorerSessionID) == nil {
		t.Fatalf("expected explorer session to remain present")
	}

	screen.closeChatByID("chat-01")
	if store.sessionByID("chat-01") != nil {
		t.Fatalf("expected ordinary chat session to close")
	}
}

// TestChatScreen_HandleExplorerSettingsChoice_GraphScopeReloadsArtifacts verifies graph-scope toggles immediately refresh artifact rows.
func TestChatScreen_HandleExplorerSettingsChoice_GraphScopeReloadsArtifacts(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	var requests []ArtifactListRequest
	service.artifactListFn = func(req ArtifactListRequest) (ArtifactListResponse, error) {
		requests = append(requests, req)
		return ArtifactListResponse{
			GraphRefs: req.GraphRefs,
			Artifacts: []ArtifactListItem{{
				GraphRef:    firstGraphRef(req.GraphRefs),
				ArtifactRef: "github.com/acme/project",
				Branch:      "main",
			}},
		}, nil
	}

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: newGraphExplorerState([]string{"local", "remote"}, "local"),
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)

	cmd := screen.handleExplorerSettingsChoice(modalResultMsg{
		ID:        modalIDExplorerSettings,
		Confirmed: true,
		Choice:    "explorer-settings:toggle:graph-scope",
	})
	if cmd == nil {
		t.Fatalf("expected graph-scope toggle command")
	}
	processCmdMsg(t, screen, cmd(), 0)

	session := store.activeSession()
	if session == nil || session.Explorer == nil {
		t.Fatalf("expected active explorer session")
	}
	if session.Explorer.graphScopeLabel() != "remote" {
		t.Fatalf("graphScopeLabel = %q, want remote", session.Explorer.graphScopeLabel())
	}
	if len(requests) != 1 {
		t.Fatalf("artifact requests = %d, want 1", len(requests))
	}
	if !slices.Equal(requests[0].GraphRefs, []string{"remote"}) {
		t.Fatalf("GraphRefs = %#v, want remote-only reload", requests[0].GraphRefs)
	}
	if len(session.Explorer.artifacts) != 1 || session.Explorer.artifacts[0].GraphRef != "remote" {
		t.Fatalf("unexpected reloaded artifacts: %#v", session.Explorer.artifacts)
	}
}

// TestAppHandleModalResult_ExplorerSettingsEnterClosesModal verifies enter-applied explorer settings return to the explorer view.
func TestAppHandleModalResult_ExplorerSettingsEnterClosesModal(t *testing.T) {
	t.Parallel()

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
	app.modal = nil
	_, cmd := app.Update(createWorkspaceChatMsg{Kind: chatKindGraphExplorer, Custom: false})
	runAppCmd(t, app, cmd, 0)

	session := app.store.activeSession()
	if session == nil || session.Explorer == nil {
		t.Fatalf("expected explorer session")
	}
	screen, ok := app.screen.(*chatScreen)
	if !ok || screen == nil {
		t.Fatalf("expected chat screen")
	}
	app.modal = screen.newExplorerSettingsModal(session)
	if app.modal == nil {
		t.Fatalf("expected explorer settings modal")
	}

	_, cmd = app.handleModalResult(modalResultMsg{
		ID:        modalIDExplorerSettings,
		Confirmed: true,
		Choice:    "explorer-settings:toggle:search-mode",
		Selection: 0,
	})
	runAppCmd(t, app, cmd, 0)

	if app.modal != nil {
		t.Fatalf("expected explorer settings modal to close after enter apply")
	}
	if session.Explorer.searchMode != graphExplorerSearchVector {
		t.Fatalf("searchMode = %q, want %q", session.Explorer.searchMode, graphExplorerSearchVector)
	}
}

// TestAppHandleModalResult_ExplorerSettingsSpaceKeepsModalOpen verifies space toggles settings while keeping the modal visible.
func TestAppHandleModalResult_ExplorerSettingsSpaceKeepsModalOpen(t *testing.T) {
	t.Parallel()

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
	app.modal = nil
	_, cmd := app.Update(createWorkspaceChatMsg{Kind: chatKindGraphExplorer, Custom: false})
	runAppCmd(t, app, cmd, 0)

	session := app.store.activeSession()
	if session == nil || session.Explorer == nil {
		t.Fatalf("expected explorer session")
	}
	screen, ok := app.screen.(*chatScreen)
	if !ok || screen == nil {
		t.Fatalf("expected chat screen")
	}
	app.modal = screen.newExplorerSettingsModal(session)
	if app.modal == nil {
		t.Fatalf("expected explorer settings modal")
	}

	_, cmd = app.handleModalResult(modalResultMsg{
		ID:        modalIDExplorerSettings,
		Confirmed: true,
		Choice:    "explorer-settings:toggle:search-mode",
		KeepOpen:  true,
		Selection: 0,
	})
	runAppCmd(t, app, cmd, 0)

	if app.modal == nil {
		t.Fatalf("expected explorer settings modal to stay open after space toggle")
	}
	if session.Explorer.searchMode != graphExplorerSearchVector {
		t.Fatalf("searchMode = %q, want %q", session.Explorer.searchMode, graphExplorerSearchVector)
	}
	view := stripANSI(app.modal.View())
	if !strings.Contains(view, "Search mode: vector") {
		t.Fatalf("expected refreshed modal contents, got %q", view)
	}
}

// TestChatScreen_HandleExplorerKey_StructureDownRequiresStructuralMode verifies "]" no longer overloads generic graph traversal from non-structural datasets.
func TestChatScreen_HandleExplorerKey_StructureDownRequiresStructuralMode(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 30)
	explorer.setSearchResults(SearchResponse{
		GraphRefs: []string{"local"},
		Results: []SearchResult{{
			GraphRef:    "local",
			ID:          "node-1",
			NodeType:    "block",
			ArtifactRef: "github.com/acme/project",
			Branch:      "main",
			FilePath:    "main.go",
			Summary:     "handles explorer search",
		}},
	})

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerDetail)

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("]")})
	if cmd != nil {
		t.Fatalf("expected no structural descend command from search results")
	}

	session := store.activeSession()
	if session == nil || session.Explorer == nil {
		t.Fatalf("expected active explorer session")
	}
	if session.Explorer.listMode != graphExplorerListSearch {
		t.Fatalf("listMode = %q, want %q", session.Explorer.listMode, graphExplorerListSearch)
	}
	item, ok := session.Explorer.selectedNode()
	if !ok || item.id != "node-1" {
		t.Fatalf("selected node = %#v, want node-1", item)
	}
}

// TestChatScreen_HandleExplorerKey_StructureBackPopsLocalHistory verifies "[" restores the previous structural level without a second graph request.
func TestChatScreen_HandleExplorerKey_StructureBackPopsLocalHistory(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	outboundCalls := 0
	service.graphNavFn = func(req GraphNavRequest) (GraphNavResponse, error) {
		outboundCalls++
		return GraphNavResponse{
			GraphRef:       firstGraphRef(req.Scope.GraphRefs),
			ArtifactRef:    req.Scope.ArtifactRef,
			Branch:         req.Scope.Branch,
			NodeID:         req.NodeID,
			Edge:           req.Edge,
			Direction:      req.Direction,
			TraversalScope: req.TraversalScope,
			Depth:          req.Depth,
			Limit:          req.Limit,
			Results: []GraphNavItem{{
				ID:          "github.com/acme/project/store/ClientStore",
				ArtifactRef: req.Scope.ArtifactRef,
				Branch:      req.Scope.Branch,
				ParentID:    req.NodeID,
				FilePath:    "store/store.go",
				BlockKind:   "function",
			}},
		}, nil
	}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 30)
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"packages": []map[string]any{{
					"id": "github.com/acme/project/store",
				}},
			},
		}),
	})

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("]")})
	if cmd == nil {
		t.Fatalf("expected descend command")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if outboundCalls != 1 {
		t.Fatalf("outboundCalls = %d, want 1", outboundCalls)
	}
	session := store.activeSession()
	if session == nil || session.Explorer == nil {
		t.Fatalf("expected active explorer session")
	}
	item, ok := session.Explorer.selectedNode()
	if !ok || item.id != "github.com/acme/project/store/ClientStore" {
		t.Fatalf("selected node after descend = %#v", item)
	}

	_, cmd = screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("[")})
	if cmd == nil {
		t.Fatalf("expected local pop to restore detail request for the selected structural node")
	}
	processCmdMsg(t, screen, cmd(), 0)
	if outboundCalls != 1 {
		t.Fatalf("outboundCalls after pop = %d, want 1", outboundCalls)
	}
	if session.Explorer.listMode != graphExplorerListStructure {
		t.Fatalf("listMode after pop = %q, want %q", session.Explorer.listMode, graphExplorerListStructure)
	}
	item, ok = session.Explorer.selectedNode()
	if !ok || item.id != "github.com/acme/project/store" {
		t.Fatalf("selected node after pop = %#v, want package root", item)
	}
}

// TestChatScreen_HandleExplorerKey_StructureDownNoOpOnLeaf verifies structural descend does nothing from leaf-level blocks.
func TestChatScreen_HandleExplorerKey_StructureDownNoOpOnLeaf(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 30)
	explorer.listMode = graphExplorerListStructure
	explorer.structureItems = []graphExplorerNodeItem{{
		graphRef:    "local",
		id:          "github.com/acme/project/app/SessionFilter",
		artifactRef: "github.com/acme/project",
		branch:      "main",
		nodeType:    "function",
		label:       "app/SessionFilter",
	}}
	explorer.rebuildList()
	explorer.refreshDetailFromSelection()

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("]")})
	if cmd != nil {
		t.Fatalf("expected no descend command on leaf node")
	}
	if len(explorer.structureHistory) != 0 {
		t.Fatalf("structureHistory = %d, want 0", len(explorer.structureHistory))
	}
}

// TestChatScreen_HandleExplorerKey_StructureDownRequestsTypeChildren verifies type-like rows can descend into owned method children.
func TestChatScreen_HandleExplorerKey_StructureDownRequestsTypeChildren(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	var captured GraphNavRequest
	service.graphNavFn = func(req GraphNavRequest) (GraphNavResponse, error) {
		captured = req
		return GraphNavResponse{
			GraphRef:       firstGraphRef(req.Scope.GraphRefs),
			ArtifactRef:    req.Scope.ArtifactRef,
			Branch:         req.Scope.Branch,
			NodeID:         req.NodeID,
			Edge:           req.Edge,
			Direction:      req.Direction,
			TraversalScope: req.TraversalScope,
			Results: []GraphNavItem{{
				ID:          "github.com/acme/project/app/Service.Run",
				ArtifactRef: req.Scope.ArtifactRef,
				Branch:      req.Scope.Branch,
				ParentID:    req.NodeID,
				BlockKind:   "method",
				TailSymbol:  "Service.Run",
				FilePath:    "app/service.go",
			}},
		}, nil
	}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 30)
	explorer.listMode = graphExplorerListStructure
	explorer.structureItems = []graphExplorerNodeItem{{
		graphRef:      "local",
		id:            "github.com/acme/project/app/Service",
		artifactRef:   "github.com/acme/project",
		branch:        "main",
		nodeType:      "struct",
		blockKind:     "struct",
		label:         "Service",
		filePath:      "app/service.go",
		snapshotStart: 7,
	}}
	item := explorer.structureItems[0]
	explorer.nodeFullCache[explorerNodeFullCacheKey(item.graphRef, item.artifactRef, item.branch, item.id, graphExplorerNodeFullDetailModeNormal, item.snapshotStart)] = NodeFullResponse{
		GraphRef:    item.graphRef,
		ArtifactRef: item.artifactRef,
		Branch:      item.branch,
		NodeID:      item.id,
		DetailMode:  graphExplorerNodeFullDetailModeNormal,
		Snapshot:    item.snapshotStart,
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"node": []map[string]any{{
					"id":           item.id,
					"contains_ids": []string{"github.com/acme/project/app/Service.Run"},
					"code.contains": []map[string]any{{
						"id":           "github.com/acme/project/app/Service.Run",
						"artifact_ref": item.artifactRef,
						"branch":       item.branch,
						"parent_id":    item.id,
						"block_kind":   "method",
						"tail_symbol":  "Service.Run",
					}},
				}},
			},
		}),
	}
	explorer.rebuildList()
	explorer.refreshDetailFromSelection()

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	cmd, handled := screen.handleExplorerKey(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("]")})
	if !handled {
		t.Fatalf("expected structural descend to be handled for a struct row with methods")
	}
	if cmd == nil {
		t.Fatalf("expected structural descend command for a struct row with methods")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if captured.NodeID != "github.com/acme/project/app/Service" {
		t.Fatalf("graph traversal node = %q, want selected struct row", captured.NodeID)
	}
	if captured.Edge != "code.contains" {
		t.Fatalf("graph traversal edge = %q, want code.contains", captured.Edge)
	}
	if captured.Direction != "outbound" {
		t.Fatalf("graph traversal direction = %q, want outbound", captured.Direction)
	}
}

// TestChatScreen_HandleExplorerKey_StructureDownSkipsKnownEmptyType verifies cached empty type detail keeps `]` as a no-op.
func TestChatScreen_HandleExplorerKey_StructureDownSkipsKnownEmptyType(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 30)
	explorer.listMode = graphExplorerListStructure
	item := graphExplorerNodeItem{
		graphRef:    "local",
		id:          "github.com/acme/project/app/Config",
		artifactRef: "github.com/acme/project",
		branch:      "main",
		nodeType:    "struct",
		blockKind:   "struct",
		label:       "Config",
		filePath:    "app/service.go",
	}
	explorer.structureItems = []graphExplorerNodeItem{item}
	explorer.nodeFullCache[explorerNodeFullCacheKey(item.graphRef, item.artifactRef, item.branch, item.id, graphExplorerNodeFullDetailModeNormal, item.snapshotStart)] = NodeFullResponse{
		GraphRef:    item.graphRef,
		ArtifactRef: item.artifactRef,
		Branch:      item.branch,
		NodeID:      item.id,
		DetailMode:  graphExplorerNodeFullDetailModeNormal,
		Snapshot:    item.snapshotStart,
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"node": []map[string]any{{
					"id":            item.id,
					"contains_ids":  []string{},
					"code.contains": []map[string]any{},
				}},
			},
		}),
	}
	explorer.rebuildList()
	explorer.refreshDetailFromSelection()

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	cmd, handled := screen.handleExplorerKey(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("]")})
	if handled {
		t.Fatalf("expected cached empty struct row to keep descend as a no-op")
	}
	if cmd != nil {
		t.Fatalf("expected no structural descend command for a cached empty struct row")
	}
}

// TestChatScreen_HandleExplorerKey_StructureDownSkipsTypeWithoutCachedDetail verifies type rows stay non-descendable until node detail proves owned children.
func TestChatScreen_HandleExplorerKey_StructureDownSkipsTypeWithoutCachedDetail(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 30)
	explorer.listMode = graphExplorerListStructure
	explorer.structureItems = []graphExplorerNodeItem{{
		graphRef:    "local",
		id:          "github.com/acme/project/app/Service",
		artifactRef: "github.com/acme/project",
		branch:      "main",
		nodeType:    "struct",
		blockKind:   "struct",
		label:       "Service",
		filePath:    "app/service.go",
	}}
	explorer.rebuildList()
	explorer.refreshDetailFromSelection()

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	cmd, handled := screen.handleExplorerKey(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("]")})
	if handled {
		t.Fatalf("expected type row without cached detail to keep descend as a no-op")
	}
	if cmd != nil {
		t.Fatalf("expected no structural descend command without cached type detail")
	}
}

// TestChatScreen_HandleExplorerKey_StructureUpNoOpAtRoot verifies structural up does nothing at the top structural frontier.
func TestChatScreen_HandleExplorerKey_StructureUpNoOpAtRoot(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 30)
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"packages": []map[string]any{{
					"id":           "github.com/acme/project/app",
					"artifact_ref": "github.com/acme/project",
					"branch":       "main",
					"block_kind":   "package",
				}},
			},
		}),
	})

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	cmd, handled := screen.handleExplorerKey(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("[")})
	if handled {
		t.Fatalf("expected structural root back to be ignored")
	}
	if cmd != nil {
		t.Fatalf("expected no async command at structural root")
	}
	if explorer.listMode != graphExplorerListStructure {
		t.Fatalf("listMode = %q, want %q", explorer.listMode, graphExplorerListStructure)
	}
	if len(explorer.structureHistory) != 0 {
		t.Fatalf("structureHistory = %d, want 0", len(explorer.structureHistory))
	}
}

// TestGraphExplorerState_PopStructureLevelRestoresParentSelection verifies local structural back restores the previously selected parent row.
func TestGraphExplorerState_PopStructureLevelRestoresParentSelection(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 30)
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"projects": []map[string]any{{
					"id":             "project:github.com/acme/project",
					"artifact_ref":   "github.com/acme/project",
					"branch":         "main",
					"block_kind":     "project",
					"snapshot_start": 2,
				}},
			},
		}),
	})
	project, ok := explorer.selectedNode()
	if !ok {
		t.Fatalf("expected selected project row")
	}
	explorer.setStructureNavigation(GraphNavResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		NodeID:      project.id,
		Results: []GraphNavItem{
			{ID: "github.com/acme/project/app", ArtifactRef: "github.com/acme/project@main", Branch: "main", BlockKind: "package"},
			{ID: "github.com/acme/project/store", ArtifactRef: "github.com/acme/project@main", Branch: "main", BlockKind: "package"},
		},
	}, "outbound", project, false)
	explorer.list.Select(1)
	selectedPackage, ok := explorer.selectedNode()
	if !ok {
		t.Fatalf("expected selected package row")
	}
	explorer.setStructureNavigation(GraphNavResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		NodeID:      selectedPackage.id,
		Results: []GraphNavItem{{
			ID:          "github.com/acme/project/store/ClientStore",
			ArtifactRef: "github.com/acme/project@main",
			Branch:      "main",
			BlockKind:   "struct",
		}},
	}, "outbound", selectedPackage, false)

	if !explorer.popStructureLevel() {
		t.Fatalf("expected structural pop to succeed")
	}
	item, ok := explorer.selectedNode()
	if !ok || item.id != selectedPackage.id {
		t.Fatalf("selected node after pop = %#v, want previously selected parent package", item)
	}
}

// TestChatScreen_HandleExplorerKey_GraphTraverseAndEscReturn verifies {} enter graph mode and Esc restores the prior structural location.
func TestChatScreen_HandleExplorerKey_GraphTraverseAndEscReturn(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	directions := []string{}
	nodeIDs := []string{}
	edges := []string{}
	service.graphNavFn = func(req GraphNavRequest) (GraphNavResponse, error) {
		directions = append(directions, req.Direction)
		nodeIDs = append(nodeIDs, req.NodeID)
		edges = append(edges, req.Edge)
		return GraphNavResponse{
			GraphRef:       firstGraphRef(req.Scope.GraphRefs),
			ArtifactRef:    req.Scope.ArtifactRef,
			Branch:         req.Scope.Branch,
			NodeID:         req.NodeID,
			Edge:           req.Edge,
			Direction:      req.Direction,
			TraversalScope: req.TraversalScope,
			Depth:          req.Depth,
			Limit:          req.Limit,
			Results: []GraphNavItem{
				{
					ID:          req.NodeID,
					ArtifactRef: req.Scope.ArtifactRef,
					Branch:      req.Scope.Branch,
					FilePath:    "app/root.go",
					BlockKind:   "package",
				},
				{
					ID:          "github.com/acme/project/domain/Authz",
					ArtifactRef: req.Scope.ArtifactRef,
					Branch:      req.Scope.Branch,
					ParentID:    req.NodeID,
					FilePath:    "domain/authz.go",
					BlockKind:   "function",
				},
			},
		}, nil
	}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 30)
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"packages": []map[string]any{{
					"id":           "github.com/acme/project/app",
					"artifact_ref": "github.com/acme/project",
					"branch":       "main",
					"block_kind":   "package",
				}},
			},
		}),
	})

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("}")})
	if cmd == nil {
		t.Fatalf("expected outbound graph command")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if !explorer.inGraphMode() {
		t.Fatalf("expected explicit graph mode to be active")
	}
	if explorer.listMode != graphExplorerListNavigation {
		t.Fatalf("listMode = %q, want %q", explorer.listMode, graphExplorerListNavigation)
	}
	if got := slices.Clone(directions); len(got) != 1 || got[0] != "outbound" {
		t.Fatalf("directions = %#v, want outbound request", got)
	}
	if got := slices.Clone(edges); len(got) != 1 || got[0] != "code.depends_on_package" {
		t.Fatalf("edges = %#v, want package dependency traversal", got)
	}
	if len(explorer.list.Items()) != 2 {
		t.Fatalf("graph frontier item count = %d, want 2 after filtering root and grouping", len(explorer.list.Items()))
	}
	if item, ok := explorer.selectedNode(); !ok || item.id != "github.com/acme/project/domain/Authz" {
		t.Fatalf("selected graph frontier row = %#v, want dependency child", item)
	}

	_, cmd = screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("{")})
	if cmd == nil {
		t.Fatalf("expected inbound graph command")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if got := slices.Clone(directions); len(got) != 2 || got[0] != "outbound" || got[1] != "inbound" {
		t.Fatalf("directions = %#v, want outbound then inbound", got)
	}
	if got := slices.Clone(nodeIDs); len(got) != 2 || got[0] != "github.com/acme/project/app" || got[1] != "github.com/acme/project/app" {
		t.Fatalf("nodeIDs = %#v, want anchored root on both requests", got)
	}

	if _, handled := screen.HandleBack(); !handled {
		t.Fatalf("expected esc/back handler to restore structural mode")
	}
	if explorer.inGraphMode() {
		t.Fatalf("expected graph mode to be cleared after esc")
	}
	if explorer.listMode != graphExplorerListStructure {
		t.Fatalf("listMode after esc = %q, want %q", explorer.listMode, graphExplorerListStructure)
	}
	item, ok := explorer.selectedNode()
	if !ok || item.id != "github.com/acme/project/app" {
		t.Fatalf("selected structural node after esc = %#v, want original package row", item)
	}
}

// TestGraphExplorerEnterGraphNavigation_EmptyFrontierFiltersRoot verifies graph mode drops the root row and shows an explicit empty state when no neighbors remain.
func TestGraphExplorerEnterGraphNavigation_EmptyFrontierFiltersRoot(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 24)
	root := graphExplorerNodeItem{
		graphRef:    "local",
		id:          "github.com/acme/project/app",
		artifactRef: "github.com/acme/project",
		branch:      "main",
		nodeType:    "package",
		label:       "app",
	}
	explorer.enterGraphNavigation(GraphNavResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		NodeID:         root.id,
		Edge:           "code.depends_on_package",
		Direction:      "outbound",
		TraversalScope: "artifact",
		Depth:          2,
		Limit:          5,
		Results: []GraphNavItem{{
			ID:          root.id,
			ArtifactRef: "github.com/acme/project",
			Branch:      "main",
			FilePath:    "app/root.go",
			BlockKind:   "package",
		}},
	}, root)

	if len(explorer.list.Items()) != 0 {
		t.Fatalf("graph frontier item count = %d, want 0 when only the root was returned", len(explorer.list.Items()))
	}
	if !strings.Contains(explorer.detailText, "No dependencies `code.depends_on_package` neighbors") {
		t.Fatalf("detailText = %q, want explicit empty frontier guidance", explorer.detailText)
	}
}

// TestChatScreen_HandleExplorerKey_GraphTraverseUnsupportedNodePreservesState verifies unsupported rows do not mutate graph traversal state.
func TestChatScreen_HandleExplorerKey_GraphTraverseUnsupportedNodePreservesState(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 30)
	explorer.navDirection = "inbound"
	explorer.navEdge = "code.depends_on"
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"projects": []map[string]any{{
					"id":                 "project:github.com/acme/project",
					"artifact_ref":       "github.com/acme/project",
					"branch":             "main",
					"version_start":      2,
					"snapshot_start":     1,
					"version_semver_str": "v0.2.0",
				}},
			},
		}),
	})

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("}")})
	if cmd != nil {
		t.Fatalf("expected no graph traversal command for project row")
	}
	if explorer.navDirection != "inbound" {
		t.Fatalf("navDirection = %q, want unchanged inbound", explorer.navDirection)
	}
	if explorer.navEdge != "code.depends_on" {
		t.Fatalf("navEdge = %q, want unchanged code.depends_on", explorer.navEdge)
	}
	if explorer.inGraphMode() {
		t.Fatalf("expected unsupported project row to stay out of graph mode")
	}
}

// TestChatScreen_HandleExplorerKey_GraphUpRestoresAnchoredRoot verifies "[" exits graph mode back to the structural root selection.
func TestChatScreen_HandleExplorerKey_GraphUpRestoresAnchoredRoot(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 30)
	root := graphExplorerNodeItem{
		graphRef:      "local",
		id:            "github.com/acme/project/app",
		artifactRef:   "github.com/acme/project",
		branch:        "main",
		nodeType:      "package",
		label:         "app",
		snapshotStart: 2,
		parentID:      "project:github.com/acme/project",
	}
	explorer.structureRoot = ArtifactListItem{GraphRef: "local", ArtifactRef: "github.com/acme/project", Branch: "main"}
	explorer.structureItems = []graphExplorerNodeItem{root}
	explorer.listMode = graphExplorerListStructure
	explorer.rebuildList()
	explorer.restoreSelection(root.cacheKey())
	child := graphExplorerNodeItem{
		graphRef:      "local",
		id:            "github.com/acme/project/app/SessionFilter",
		artifactRef:   "github.com/acme/project",
		branch:        "main",
		nodeType:      "block",
		label:         "SessionFilter",
		snapshotStart: 2,
		parentID:      "github.com/acme/project/app",
	}
	explorer.enterGraphNavigation(GraphNavResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		NodeID:         root.id,
		Edge:           "code.depends_on_package",
		Direction:      "outbound",
		TraversalScope: "artifact",
		Results: []GraphNavItem{{
			ID:          child.id,
			ArtifactRef: child.artifactRef,
			Branch:      child.branch,
			BlockKind:   "func",
			FilePath:    "app/session_filter.go",
			ParentID:    child.parentID,
		}},
	}, root)
	explorer.rebuildList()

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	cmd, handled := screen.handleExplorerKey(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("[")})
	if !handled {
		t.Fatalf("expected graph back key to be handled")
	}
	if cmd == nil {
		t.Fatalf("expected graph back to restore the prior structural view and reload detail")
	}
	processCmdMsg(t, screen, cmd(), 0)
	if explorer.inGraphMode() {
		t.Fatalf("expected graph mode to be cleared after [")
	}
	if explorer.listMode != graphExplorerListStructure {
		t.Fatalf("listMode = %q, want structure", explorer.listMode)
	}
	item, ok := explorer.selectedNode()
	if !ok || item.id != root.id {
		t.Fatalf("selected structural node = %#v, want anchored root", item)
	}
}

// TestChatScreen_RequestExplorerRefresh_GraphModeRecomputesEdge verifies graph refresh uses the anchored root semantics instead of stale nav state.
func TestChatScreen_RequestExplorerRefresh_GraphModeRecomputesEdge(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	var captured GraphNavRequest
	service.graphNavFn = func(req GraphNavRequest) (GraphNavResponse, error) {
		captured = req
		return GraphNavResponse{
			GraphRef:       firstGraphRef(req.Scope.GraphRefs),
			ArtifactRef:    req.Scope.ArtifactRef,
			Branch:         req.Scope.Branch,
			NodeID:         req.NodeID,
			Edge:           req.Edge,
			Direction:      req.Direction,
			TraversalScope: req.TraversalScope,
			Depth:          req.Depth,
			Results: []GraphNavItem{{
				ID:          req.NodeID,
				ArtifactRef: req.Scope.ArtifactRef,
				Branch:      req.Scope.Branch,
				FilePath:    "app/root.go",
				BlockKind:   "package",
			}},
		}, nil
	}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 24)
	root := graphExplorerNodeItem{
		graphRef:         "local",
		id:               "github.com/acme/project/app",
		artifactRef:      "github.com/acme/project",
		branch:           "main",
		nodeType:         "package",
		label:            "app",
		snapshotStart:    3,
		versionSemverStr: "v0.3.0",
	}
	explorer.listMode = graphExplorerListStructure
	explorer.structureRoot = ArtifactListItem{GraphRef: "local", ArtifactRef: "github.com/acme/project", Branch: "main"}
	explorer.structureItems = []graphExplorerNodeItem{root}
	explorer.rebuildList()
	explorer.enterGraphNavigation(GraphNavResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		NodeID:         root.id,
		Edge:           "code.depends_on_package",
		Direction:      "outbound",
		TraversalScope: "artifact",
		Depth:          2,
		Limit:          5,
		Results: []GraphNavItem{{
			ID:          root.id,
			ArtifactRef: "github.com/acme/project",
			Branch:      "main",
			FilePath:    "app/root.go",
			BlockKind:   "package",
		}},
	}, root)
	explorer.navEdge = "code.calls"

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)

	cmd := screen.requestExplorerRefresh(store.activeSession())
	if cmd == nil {
		t.Fatalf("expected graph refresh command")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if captured.Edge != "code.depends_on_package" {
		t.Fatalf("refresh graph edge = %q, want recomputed package dependency edge", captured.Edge)
	}
	if captured.Snapshot != 3 {
		t.Fatalf("refresh graph snapshot = %d, want 3", captured.Snapshot)
	}
}

// TestChatScreen_RequestExplorerRefresh_GraphModeFallsBackFromUnsupportedRoot verifies refresh-in-place does not strand graph mode on stale unsupported roots.
func TestChatScreen_RequestExplorerRefresh_GraphModeFallsBackFromUnsupportedRoot(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	var captured GraphNavRequest
	service.graphNavFn = func(req GraphNavRequest) (GraphNavResponse, error) {
		captured = req
		return GraphNavResponse{
			GraphRef:       firstGraphRef(req.Scope.GraphRefs),
			ArtifactRef:    req.Scope.ArtifactRef,
			Branch:         req.Scope.Branch,
			NodeID:         req.NodeID,
			Edge:           req.Edge,
			Direction:      req.Direction,
			TraversalScope: req.TraversalScope,
			Depth:          req.Depth,
			Results: []GraphNavItem{{
				ID:          req.NodeID,
				ArtifactRef: req.Scope.ArtifactRef,
				Branch:      req.Scope.Branch,
				FilePath:    "app/root.go",
				BlockKind:   "package",
			}},
		}, nil
	}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 24)
	root := graphExplorerNodeItem{
		graphRef:      "local",
		id:            "project:github.com/acme/project",
		artifactRef:   "github.com/acme/project",
		branch:        "main",
		nodeType:      "project",
		label:         "v0.2.0",
		snapshotStart: 2,
	}
	child := graphExplorerNodeItem{
		graphRef:      "local",
		id:            "github.com/acme/project/app",
		artifactRef:   "github.com/acme/project",
		branch:        "main",
		nodeType:      "package",
		label:         "app",
		snapshotStart: 2,
	}
	explorer.enterGraphNavigation(GraphNavResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		NodeID:         root.id,
		Edge:           "code.depends_on",
		Direction:      "outbound",
		TraversalScope: "artifact",
		Depth:          2,
		Limit:          5,
		Results: []GraphNavItem{{
			ID:          child.id,
			ArtifactRef: child.artifactRef,
			Branch:      child.branch,
			BlockKind:   "package",
			FilePath:    "app/root.go",
		}},
	}, root)
	explorer.rebuildList()

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)

	cmd := screen.requestExplorerRefresh(store.activeSession())
	if cmd == nil {
		t.Fatalf("expected graph refresh command")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if captured.NodeID != child.id {
		t.Fatalf("refresh graph node = %q, want selected frontier child", captured.NodeID)
	}
	if captured.Edge != "code.depends_on_package" {
		t.Fatalf("refresh graph edge = %q, want package dependency edge", captured.Edge)
	}
}

// TestChatScreen_HandleExplorerKey_GraphTraverseFallsBackFromUnsupportedRoot verifies stale unsupported graph roots do not strand dependency traversal.
func TestChatScreen_HandleExplorerKey_GraphTraverseFallsBackFromUnsupportedRoot(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	var captured GraphNavRequest
	service.graphNavFn = func(req GraphNavRequest) (GraphNavResponse, error) {
		captured = req
		return GraphNavResponse{
			GraphRef:       firstGraphRef(req.Scope.GraphRefs),
			ArtifactRef:    req.Scope.ArtifactRef,
			Branch:         req.Scope.Branch,
			NodeID:         req.NodeID,
			Edge:           req.Edge,
			Direction:      req.Direction,
			TraversalScope: req.TraversalScope,
			Depth:          req.Depth,
			Results: []GraphNavItem{{
				ID:          req.NodeID,
				ArtifactRef: req.Scope.ArtifactRef,
				Branch:      req.Scope.Branch,
				FilePath:    "app/root.go",
				BlockKind:   "package",
			}},
		}, nil
	}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 24)
	root := graphExplorerNodeItem{
		graphRef:         "local",
		id:               "project:github.com/acme/project",
		artifactRef:      "github.com/acme/project",
		branch:           "main",
		nodeType:         "project",
		label:            "v0.2.0",
		snapshotStart:    2,
		versionSemverStr: "v0.2.0",
	}
	child := graphExplorerNodeItem{
		graphRef:      "local",
		id:            "github.com/acme/project/app",
		artifactRef:   "github.com/acme/project",
		branch:        "main",
		nodeType:      "package",
		label:         "app",
		snapshotStart: 2,
	}
	explorer.enterGraphNavigation(GraphNavResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		NodeID:         root.id,
		Edge:           "code.depends_on",
		Direction:      "outbound",
		TraversalScope: "artifact",
		Depth:          2,
		Limit:          5,
		Results: []GraphNavItem{{
			ID:          child.id,
			ArtifactRef: child.artifactRef,
			Branch:      child.branch,
			BlockKind:   "package",
			FilePath:    "app/root.go",
		}},
	}, root)
	explorer.rebuildList()

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("}")})
	if cmd == nil {
		t.Fatalf("expected graph traversal command")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if captured.NodeID != child.id {
		t.Fatalf("graph traversal node = %q, want selected frontier child", captured.NodeID)
	}
}

// TestChatScreen_HandleExplorerKey_GraphBackRestoresAnchoredRoot verifies "[" returns to the structural root instead of following the selected frontier parent.
func TestChatScreen_HandleExplorerKey_GraphBackRestoresAnchoredRoot(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 24)
	root := graphExplorerNodeItem{
		graphRef:      "local",
		id:            "github.com/acme/project/app",
		artifactRef:   "github.com/acme/project",
		branch:        "main",
		nodeType:      "package",
		label:         "app",
		snapshotStart: 2,
	}
	explorer.structureRoot = ArtifactListItem{GraphRef: "local", ArtifactRef: "github.com/acme/project", Branch: "main"}
	explorer.structureItems = []graphExplorerNodeItem{root}
	explorer.listMode = graphExplorerListStructure
	explorer.rebuildList()
	explorer.restoreSelection(root.cacheKey())
	child := graphExplorerNodeItem{
		graphRef:      "local",
		id:            "github.com/acme/project/app/service",
		artifactRef:   "github.com/acme/project",
		branch:        "main",
		parentID:      root.id,
		nodeType:      "package",
		blockKind:     "package",
		label:         "service",
		snapshotStart: 2,
	}
	explorer.enterGraphNavigation(GraphNavResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		NodeID:         root.id,
		Edge:           "code.depends_on",
		Direction:      "outbound",
		TraversalScope: "artifact",
		Depth:          2,
		Results: []GraphNavItem{{
			ID:          child.id,
			ArtifactRef: child.artifactRef,
			Branch:      child.branch,
			ParentID:    child.parentID,
			BlockKind:   child.blockKind,
			FilePath:    "app/service/service.go",
		}},
	}, root)
	explorer.rebuildList()

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	cmd, handled := screen.handleExplorerKey(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("[")})
	if !handled {
		t.Fatalf("expected graph back key to be handled")
	}
	if cmd == nil {
		t.Fatalf("expected graph back to restore the prior structural view and reload detail")
	}
	processCmdMsg(t, screen, cmd(), 0)
	if explorer.inGraphMode() {
		t.Fatalf("expected graph mode to exit after [")
	}
	if explorer.listMode != graphExplorerListStructure {
		t.Fatalf("listMode = %q, want structure", explorer.listMode)
	}
	item, ok := explorer.selectedNode()
	if !ok || item.id != root.id {
		t.Fatalf("selected structural node = %#v, want anchored root", item)
	}
}

// TestChatScreen_HandleExplorerKey_GraphDownLeafNoOp verifies "]" does nothing when the selected graph frontier node is already a structural leaf.
func TestChatScreen_HandleExplorerKey_GraphDownLeafNoOp(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 24)
	root := graphExplorerNodeItem{
		graphRef:      "local",
		id:            "github.com/acme/project/app",
		artifactRef:   "github.com/acme/project",
		branch:        "main",
		nodeType:      "package",
		label:         "app",
		snapshotStart: 2,
	}
	child := graphExplorerNodeItem{
		graphRef:      "local",
		id:            "github.com/acme/project/app/service.Run",
		artifactRef:   "github.com/acme/project",
		branch:        "main",
		parentID:      root.id,
		nodeType:      "function",
		blockKind:     "func",
		label:         "service.Run",
		snapshotStart: 2,
	}
	explorer.enterGraphNavigation(GraphNavResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		NodeID:         root.id,
		Edge:           "code.depends_on",
		Direction:      "outbound",
		TraversalScope: "artifact",
		Depth:          2,
		Results: []GraphNavItem{{
			ID:          child.id,
			ArtifactRef: child.artifactRef,
			Branch:      child.branch,
			ParentID:    child.parentID,
			BlockKind:   child.blockKind,
			FilePath:    "app/service.go",
		}},
	}, root)
	explorer.rebuildList()

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	cmd, handled := screen.handleExplorerKey(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("]")})
	if handled {
		t.Fatalf("expected leaf block descend to be ignored")
	}
	if cmd != nil {
		t.Fatalf("expected no structural child traversal command at a leaf block")
	}
}

// TestChatScreen_HandleExplorerKey_GraphBackFallsBackFromEmptyFrontier verifies structural back can escape graph mode even when the frontier is empty.
func TestChatScreen_HandleExplorerKey_GraphBackFallsBackFromEmptyFrontier(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 24)
	root := graphExplorerNodeItem{
		graphRef:      "local",
		id:            "github.com/acme/project/app",
		artifactRef:   "github.com/acme/project",
		branch:        "main",
		nodeType:      "package",
		label:         "app",
		parentID:      "project:github.com/acme/project",
		snapshotStart: 2,
	}
	explorer.structureRoot = ArtifactListItem{GraphRef: "local", ArtifactRef: "github.com/acme/project", Branch: "main"}
	explorer.structureItems = []graphExplorerNodeItem{root}
	explorer.listMode = graphExplorerListStructure
	explorer.rebuildList()
	explorer.restoreSelection(root.cacheKey())
	explorer.enterGraphNavigation(GraphNavResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		NodeID:         root.id,
		Edge:           "code.depends_on_package",
		Direction:      "outbound",
		TraversalScope: "artifact",
		Depth:          2,
		Limit:          5,
		Results: []GraphNavItem{{
			ID:          root.id,
			ArtifactRef: root.artifactRef,
			Branch:      root.branch,
			BlockKind:   "package",
			FilePath:    "app/root.go",
		}},
	}, root)
	explorer.rebuildList()

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	cmd, handled := screen.handleExplorerKey(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("[")})
	if !handled {
		t.Fatalf("expected graph back key to be handled")
	}
	if cmd == nil {
		t.Fatalf("expected empty-frontier graph back to restore the prior structural view and reload detail")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if explorer.inGraphMode() {
		t.Fatalf("expected graph mode to exit after [")
	}
	if explorer.listMode != graphExplorerListStructure {
		t.Fatalf("listMode = %q, want structure", explorer.listMode)
	}
	item, ok := explorer.selectedNode()
	if !ok {
		t.Fatalf("expected selected structural row after structural back")
	}
	if item.id != root.id {
		t.Fatalf("selected node = %q, want anchored root row", item.id)
	}
}

// TestChatScreen_ActivateConversation_RefreshesExplorerViewport verifies conversation re-entry refreshes explorer sizing after leaving process logs.
func TestChatScreen_ActivateConversation_RefreshesExplorerViewport(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	explorer := newGraphExplorerState([]string{"local"}, "local")
	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.view = workspaceViewProcessLogs
	explorer.width = 0
	explorer.height = 0

	screen.activateConversation()

	if explorer.width == 0 || explorer.height == 0 {
		t.Fatalf("expected explorer viewport to be refreshed on conversation activation, got %dx%d", explorer.width, explorer.height)
	}
}

// TestChatScreen_HandleExplorerKey_IgnoresTraverseWhilePending verifies structural traversal does not enqueue overlapping requests.
func TestChatScreen_HandleExplorerKey_IgnoresTraverseWhilePending(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 30)
	explorer.setSearchResults(SearchResponse{
		GraphRefs: []string{"local"},
		Results: []SearchResult{{
			GraphRef:    "local",
			ID:          "node-1",
			NodeType:    "block",
			ArtifactRef: "github.com/acme/project",
			Branch:      "main",
			FilePath:    "main.go",
			Summary:     "handles explorer search",
		}},
	})

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
		Pending:  true,
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerDetail)

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("]")})
	if cmd != nil {
		t.Fatalf("expected no traverse command while pending")
	}
}

// TestApplyListNavigationKey_ViStyle verifies explorer list navigation honors vi-style paging and bounds.
func TestApplyListNavigationKey_ViStyle(t *testing.T) {
	t.Parallel()

	model := list.New([]list.Item{
		graphExplorerNodeItem{id: "node-1", label: "node-1"},
		graphExplorerNodeItem{id: "node-2", label: "node-2"},
		graphExplorerNodeItem{id: "node-3", label: "node-3"},
		graphExplorerNodeItem{id: "node-4", label: "node-4"},
		graphExplorerNodeItem{id: "node-5", label: "node-5"},
		graphExplorerNodeItem{id: "node-6", label: "node-6"},
	}, list.NewDefaultDelegate(), 40, 4)

	if !applyListNavigationKey(&model, tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("G")}) {
		t.Fatalf("expected end navigation to be handled")
	}
	if got := model.Index(); got != 5 {
		t.Fatalf("index after G = %d, want 5", got)
	}
	if !applyListNavigationKey(&model, tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("u")}) {
		t.Fatalf("expected half-page up to be handled")
	}
	if got := model.Index(); got != 4 {
		t.Fatalf("index after u = %d, want 4", got)
	}
	if !applyListNavigationKey(&model, tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("b")}) {
		t.Fatalf("expected page up to be handled")
	}
	if got := model.Index(); got != 1 {
		t.Fatalf("index after b = %d, want 1", got)
	}
	if !applyListNavigationKey(&model, tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("g")}) {
		t.Fatalf("expected top navigation to be handled")
	}
	if got := model.Index(); got != 0 {
		t.Fatalf("index after g = %d, want 0", got)
	}
	if applyListNavigationKey(&model, tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("/")}) {
		t.Fatalf("expected / to remain unhandled for filtering")
	}
}

// TestExplorerScopeRowLabel_UsesFinalSegment verifies scope browsing only shows the final identifier segment.
func TestExplorerScopeRowLabel_UsesFinalSegment(t *testing.T) {
	t.Parallel()

	got := explorerScopeRowLabel(
		"github.com/evanmschultz/autent/deep/path/with/many/segments/that/keep/going/until/ClientStore",
		"",
		"github.com/evanmschultz/autent@main",
		"main",
	)
	if got != "ClientStore" {
		t.Fatalf("explorerScopeRowLabel() = %q, want %q", got, "ClientStore")
	}
}

// TestExplorerOverviewStructureItems_UseArtifactFallback verifies overview rows inherit the root artifact identity for relative structural labels.
func TestExplorerOverviewStructureItems_UseArtifactFallback(t *testing.T) {
	t.Parallel()

	items := explorerOverviewStructureItems(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/evanmschultz/autent@main",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"packages": []map[string]any{{
					"id": "github.com/evanmschultz/autent/store",
				}},
			},
		}),
	})
	if len(items) != 1 {
		t.Fatalf("len(items) = %d, want 1", len(items))
	}
	if got := items[0].Title(); got != "store" {
		t.Fatalf("title = %q, want %q", got, "store")
	}
}

// TestExplorerOverviewStructureItems_IncludeRepoAndSnapshots verifies overview roots keep repo metadata visible while surfacing project snapshots in the same frontier.
func TestExplorerOverviewStructureItems_IncludeRepoAndSnapshots(t *testing.T) {
	t.Parallel()

	items := explorerOverviewStructureItems(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"metadata": []map[string]any{{
					"artifact_ref": "github.com/acme/project",
					"project_snapshots": []map[string]any{
						{
							"id":                 "project:github.com/acme/project",
							"artifact_ref":       "github.com/acme/project",
							"branch":             "main",
							"snapshot_start":     2,
							"version_semver_str": "v1.2.0",
						},
					},
				}},
			},
		}),
	})

	if len(items) != 2 {
		t.Fatalf("len(items) = %d, want 2", len(items))
	}
	if items[0].nodeType != explorerNodeTypeRepo {
		t.Fatalf("first node type = %q, want repo", items[0].nodeType)
	}
	if items[1].nodeType != "project" {
		t.Fatalf("second node type = %q, want project", items[1].nodeType)
	}
}

// TestExplorerOverviewMetadataProjectSnapshots_FallsBackToRepoField verifies legacy or direct repo_project_snapshots payloads still surface project snapshots.
func TestExplorerOverviewMetadataProjectSnapshots_FallsBackToRepoField(t *testing.T) {
	t.Parallel()

	items := explorerOverviewProjectSnapshotItems(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"metadata": []map[string]any{{
					"artifact_ref": "github.com/acme/project",
					"repo_project_snapshots": []map[string]any{
						{
							"id":                 "project:github.com/acme/project",
							"artifact_ref":       "github.com/acme/project",
							"branch":             "main",
							"snapshot_start":     2,
							"version_semver_str": "v1.2.0",
						},
					},
				}},
			},
		}),
	})

	if len(items) != 1 {
		t.Fatalf("len(items) = %d, want 1", len(items))
	}
	if items[0].nodeType != "project" {
		t.Fatalf("nodeType = %q, want project", items[0].nodeType)
	}
	if got := items[0].Title(); got != "v1.2.0" {
		t.Fatalf("Title() = %q, want %q", got, "v1.2.0")
	}
}

// TestExplorerOverviewProjectSnapshotItems_ZeroDescriptorFallsBackToSnapshot verifies low-information descriptor labels do not suppress snapshot fallback labels.
func TestExplorerOverviewProjectSnapshotItems_ZeroDescriptorFallsBackToSnapshot(t *testing.T) {
	t.Parallel()

	items := explorerOverviewProjectSnapshotItems(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"metadata": []map[string]any{{
					"artifact_ref":         "github.com/acme/project",
					"snapshot_descriptors": `[{"snapshot_int":3,"module_version":"0"}]`,
					"repo_project_snapshots": []map[string]any{
						{
							"id":             "project:github.com/acme/project",
							"artifact_ref":   "github.com/acme/project",
							"branch":         "main",
							"snapshot_start": 3,
						},
					},
				}},
			},
		}),
	})

	if len(items) != 1 {
		t.Fatalf("len(items) = %d, want 1", len(items))
	}
	if got := items[0].Title(); got != "snapshot 3" {
		t.Fatalf("Title() = %q, want %q", got, "snapshot 3")
	}
}

// TestGraphExplorerState_GroupedStructureListItems_ProjectsNewestFirst verifies project scope rows stay newest-first instead of lexically sorted.
func TestGraphExplorerState_GroupedStructureListItems_ProjectsNewestFirst(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.structureItems = []graphExplorerNodeItem{
		{id: "project:one", nodeType: "project", label: "v1.0.0", versionStart: 1, snapshotStart: 1},
		{id: "project:three", nodeType: "project", label: "v3.0.0", versionStart: 3, snapshotStart: 3},
		{id: "project:two", nodeType: "project", label: "v2.0.0", versionStart: 2, snapshotStart: 2},
	}

	items := explorer.groupedStructureListItems()
	if len(items) != 4 {
		t.Fatalf("len(items) = %d, want 4", len(items))
	}
	first, ok := items[1].(graphExplorerNodeItem)
	if !ok {
		t.Fatalf("items[1] type = %T, want graphExplorerNodeItem", items[1])
	}
	second, ok := items[2].(graphExplorerNodeItem)
	if !ok {
		t.Fatalf("items[2] type = %T, want graphExplorerNodeItem", items[2])
	}
	third, ok := items[3].(graphExplorerNodeItem)
	if !ok {
		t.Fatalf("items[3] type = %T, want graphExplorerNodeItem", items[3])
	}
	if first.Title() != "v3.0.0" || second.Title() != "v2.0.0" || third.Title() != "v1.0.0" {
		t.Fatalf("project order = [%q %q %q], want newest-first", first.Title(), second.Title(), third.Title())
	}
}

// TestGraphExplorerState_HeaderLine_StructureUsesScope verifies structural browse chrome leads with the selected scope label.
func TestGraphExplorerState_HeaderLine_StructureUsesScope(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.structureRoot = ArtifactListItem{
		GraphRef:    "local",
		ArtifactRef: "github.com/evanmschultz/autent@main",
		Branch:      "main",
	}
	explorer.structureLabel = "evanmschultz/autent/store"
	explorer.listMode = graphExplorerListStructure

	got := explorer.headerLine()
	if !strings.HasPrefix(got, "Scope evanmschultz/autent/store") {
		t.Fatalf("headerLine() = %q, want scope-first header", got)
	}
	if strings.Contains(got, "github.com/") {
		t.Fatalf("headerLine() = %q, want host prefix removed", got)
	}
}

// TestGraphExplorerState_HeaderLine_StructureCompactsLongScope verifies long scope labels are suffix-compacted to fit the header budget.
func TestGraphExplorerState_HeaderLine_StructureCompactsLongScope(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.width = 60
	explorer.structureRoot = ArtifactListItem{
		GraphRef:    "local",
		ArtifactRef: "github.com/evanmschultz/hylla@main",
		Branch:      "main",
	}
	explorer.structureLabel = "evanmschultz/hylla/internal/cli/very/deep/package/path"
	explorer.listMode = graphExplorerListStructure

	got := explorer.headerLine()
	if strings.Contains(got, "evanmschultz/hylla/internal/cli/very/deep/package/path") {
		t.Fatalf("headerLine() = %q, want long scope label compacted", got)
	}
	if !strings.Contains(got, "package/path") {
		t.Fatalf("headerLine() = %q, want meaningful tail preserved", got)
	}
}

// TestGraphExplorerState_HeaderLine_NavigationUsesRootTail verifies dependency/dependent headers front-load the compact root tail.
func TestGraphExplorerState_HeaderLine_NavigationUsesRootTail(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.width = 120
	explorer.graphEntry = &graphExplorerListSnapshot{}
	explorer.navigation = &GraphNavResponse{
		ArtifactRef:    "github.com/evanmschultz/hylla",
		Branch:         "main",
		NodeID:         "github.com/evanmschultz/hylla/internal/cli/preflightErrors",
		Direction:      "outbound",
		Edge:           "code.depends_on",
		TraversalScope: "artifact",
	}

	got := explorer.headerLine()
	if !strings.HasPrefix(got, "Dependencies of preflightErrors") {
		t.Fatalf("headerLine() = %q, want root-aware navigation context first", got)
	}
	if strings.Contains(got, "internal/cli/preflightErrors") {
		t.Fatalf("headerLine() = %q, want full scope path omitted from root label", got)
	}
}

// TestGraphExplorerState_NavigationPaneHeaderUsesRootTail verifies dependency/dependent panes name the node they are related to.
func TestGraphExplorerState_NavigationPaneHeaderUsesRootTail(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 24)
	explorer.navigation = &GraphNavResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/evanmschultz/hylla",
		Branch:         "main",
		NodeID:         "github.com/evanmschultz/hylla/internal/adapters/enrich/composite/Embedder",
		Direction:      "outbound",
		TraversalScope: "artifact",
		Results: []GraphNavItem{{
			ID:          "github.com/evanmschultz/hylla/internal/core/EmbeddingRequest",
			ArtifactRef: "github.com/evanmschultz/hylla",
			Branch:      "main",
			BlockKind:   "struct",
		}},
	}
	explorer.listMode = graphExplorerListNavigation
	explorer.rebuildList()

	lines := explorer.listPaneHeaderLines()
	if len(lines) != 2 {
		t.Fatalf("len(listPaneHeaderLines) = %d, want 2", len(lines))
	}
	if got := lines[0]; got != "Embedder Dependencies" {
		t.Fatalf("pane title = %q, want root-aware dependency title", got)
	}
	if got := lines[1]; got != "Blocks used by Embedder" {
		t.Fatalf("pane subtitle = %q, want root-aware dependency subtitle", got)
	}
}

// TestGraphExplorerState_CycleSearchMode_WithoutArtifactStaysKeyword verifies graph-wide explorer state cannot cycle into artifact-only search modes.
func TestGraphExplorerState_CycleSearchMode_WithoutArtifactStaysKeyword(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.searchMode = graphExplorerSearchVector

	explorer.cycleSearchMode()

	if explorer.searchMode != graphExplorerSearchKeyword {
		t.Fatalf("searchMode = %q, want %q", explorer.searchMode, graphExplorerSearchKeyword)
	}
}

// TestGraphExplorerState_ToggleKeywordSummary_WithoutArtifactKeepsOff verifies summary keyword search stays disabled without one artifact scope.
func TestGraphExplorerState_ToggleKeywordSummary_WithoutArtifactKeepsOff(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")

	explorer.toggleKeywordField("summary")

	if explorer.keywordFields.Summary {
		t.Fatalf("expected summary keyword field to stay disabled")
	}
	req, err := explorer.searchRequest("needle")
	if err != nil {
		t.Fatalf("searchRequest: %v", err)
	}
	if slices.Contains(req.Fields, "summary") {
		t.Fatalf("Fields = %#v, did not expect summary field", req.Fields)
	}
}

// TestGraphExplorerState_DefaultKeywordSummary_WithArtifactScope verifies summary keyword search defaults on when one artifact scope is available.
func TestGraphExplorerState_DefaultKeywordSummary_WithArtifactScope(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.setArtifacts(ArtifactListResponse{
		Artifacts: []ArtifactListItem{{
			GraphRef:    "local",
			ArtifactRef: "github.com/acme/project",
			Branch:      "main",
		}},
	})

	if !explorer.keywordFields.Summary {
		t.Fatalf("expected summary keyword field to default on with artifact scope")
	}
	req, err := explorer.searchRequest("needle")
	if err != nil {
		t.Fatalf("searchRequest: %v", err)
	}
	if !slices.Contains(req.Fields, "summary") {
		t.Fatalf("Fields = %#v, want summary field by default", req.Fields)
	}
}

// TestGraphExplorerState_ClearArtifactPin_ResetsIllegalSearchState verifies clearing the last artifact scope falls back to graph-safe search semantics.
func TestGraphExplorerState_ClearArtifactPin_ResetsIllegalSearchState(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.setArtifacts(ArtifactListResponse{
		Artifacts: []ArtifactListItem{{
			GraphRef:    "local",
			ArtifactRef: "github.com/acme/project",
			Branch:      "main",
		}},
	})

	item, ok := explorer.selectedArtifact()
	if !ok {
		t.Fatalf("expected selected artifact row")
	}
	explorer.pinArtifact(item)
	explorer.searchMode = graphExplorerSearchVector
	explorer.keywordFields.Summary = true

	explorer.setArtifacts(ArtifactListResponse{})
	explorer.clearArtifactPin()

	if explorer.searchMode != graphExplorerSearchKeyword {
		t.Fatalf("searchMode = %q, want %q", explorer.searchMode, graphExplorerSearchKeyword)
	}
	if explorer.keywordFields.Summary {
		t.Fatalf("expected summary keyword field to reset")
	}
	req, err := explorer.searchRequest("needle")
	if err != nil {
		t.Fatalf("searchRequest: %v", err)
	}
	if req.ArtifactRef != "" {
		t.Fatalf("ArtifactRef = %q, want graph-wide request after clearing pin", req.ArtifactRef)
	}
}

// TestGraphExplorerSetOverview_RendersMarkdownSections verifies repo metadata detail renders structured markdown sections.
func TestGraphExplorerSetOverview_RendersMarkdownSections(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 30)
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		Limit:          10,
		IncludeSummary: true,
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"metadata": []map[string]any{{
					"current_snapshot":  7,
					"ingest_snapshot":   6,
					"latest_tag":        "v1.2.3",
					"latest_release":    "v1.2.3",
					"enrichment_mode":   "embeddings_only",
					"summary_available": true,
					"embedding_mode":    "hybrid",
					"enrichment_status": "ready",
					"processed_at":      "2026-03-21T09:00:00Z",
					"llm_cost_summary": map[string]any{
						"latest_run": map[string]any{
							"summary_failures":         2,
							"invalid_summary_payloads": 1,
							"embedding_calls":          2,
							"costs": map[string]any{
								"estimated_usd":         0.0123,
								"provider_reported_usd": 0.0119,
							},
							"updated_at": "2026-03-31T20:00:00Z",
						},
						"lineage": map[string]any{
							"embedding_calls": 4,
							"costs": map[string]any{
								"estimated_usd":         0.0345,
								"provider_reported_usd": 0.0339,
							},
							"updated_at": "2026-03-31T20:00:00Z",
						},
					},
				}},
				"projects": []map[string]any{{
					"file_path":  "cmd/hylla/main.go",
					"block_kind": "project",
					"summary":    "CLI entrypoint",
				}},
				"packages": []map[string]any{{
					"file_path":  "internal/cli/tui/chat.go",
					"block_kind": "package",
					"summary":    "TUI chat workspace",
				}},
				"blocks": []map[string]any{{
					"file_path":  "internal/cli/tui/graph_explorer.go",
					"block_kind": "function",
					"summary":    "Explorer node detail renderer",
				}},
			},
		}),
	})

	if !strings.Contains(explorer.detailText, "## Repository metadata") {
		t.Fatalf("expected repository metadata heading, got %q", explorer.detailText)
	}
	if !strings.Contains(explorer.detailText, "### Metadata") {
		t.Fatalf("expected metadata section, got %q", explorer.detailText)
	}
	if !strings.Contains(explorer.detailText, "enrichment mode") || !strings.Contains(explorer.detailText, "embeddings only") {
		t.Fatalf("expected enrichment mode row, got %q", explorer.detailText)
	}
	if !strings.Contains(explorer.detailText, "enrichment status") {
		t.Fatalf("expected enrichment status row, got %q", explorer.detailText)
	}
	if !strings.Contains(explorer.detailText, "### LLM cost") || !strings.Contains(explorer.detailText, "$0.0123") {
		t.Fatalf("expected llm cost table, got %q", explorer.detailText)
	}
	if !strings.Contains(explorer.detailText, "Provider USD") {
		t.Fatalf("expected provider usd column label, got %q", explorer.detailText)
	}
	if !strings.Contains(explorer.detailText, "summary total 2 (invalid subset 1)") {
		t.Fatalf("expected clarified failure wording, got %q", explorer.detailText)
	}
	if !strings.Contains(explorer.detailText, "acme/project") {
		t.Fatalf("expected human artifact label, got %q", explorer.detailText)
	}
}

// TestRenderExplorerMetadataSummary_ProjectSnapshotFallback verifies metadata detail still renders project snapshots when the raw payload uses repo_project_snapshots.
func TestRenderExplorerMetadataSummary_ProjectSnapshotFallback(t *testing.T) {
	t.Parallel()

	body := renderExplorerMetadataSummary(&ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"metadata": []map[string]any{{
					"artifact_ref": "github.com/acme/project",
					"repo_project_snapshots": []map[string]any{
						{
							"id":                 "project:github.com/acme/project",
							"artifact_ref":       "github.com/acme/project",
							"branch":             "main",
							"snapshot_start":     2,
							"version_semver_str": "v1.2.0",
						},
					},
				}},
			},
		}),
	})

	if !strings.Contains(body, "Project snapshots") {
		t.Fatalf("expected project snapshot table in metadata summary, got %q", body)
	}
	if !strings.Contains(body, "v1.2.0") {
		t.Fatalf("expected fallback snapshot label in metadata summary, got %q", body)
	}
}

// TestExplorerFailureSummaryLabel_InvalidIsRenderedAsSummarySubset verifies invalid payloads are shown as a subset of summary failures.
func TestExplorerFailureSummaryLabel_InvalidIsRenderedAsSummarySubset(t *testing.T) {
	t.Parallel()

	got := explorerFailureSummaryLabel(map[string]any{
		"summary_failures":         925,
		"invalid_summary_payloads": 925,
	})
	want := "summary total 925 (invalid subset 925)"
	if got != want {
		t.Fatalf("explorerFailureSummaryLabel = %q, want %q", got, want)
	}
}

// TestRenderExplorerNodeFullSummary_PromotesSummaryBeforeMetadata verifies the explorer detail view shows the summary before the metadata table.
func TestRenderExplorerNodeFullSummary_PromotesSummaryBeforeMetadata(t *testing.T) {
	t.Parallel()

	body := renderExplorerNodeFullSummary(NodeFullResponse{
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
					"docstring":      "NewClient builds the client implementation.",
					"content":        "func NewClient(...) {}",
					"visibility":     "public",
					"snapshot_start": 2,
				}},
			},
		}),
	})

	summaryIndex := strings.Index(body, "### Summary")
	metadataIndex := strings.Index(body, "### Metadata")
	if summaryIndex < 0 {
		t.Fatalf("body = %q, want summary section", body)
	}
	if metadataIndex < 0 {
		t.Fatalf("body = %q, want metadata section", body)
	}
	if summaryIndex > metadataIndex {
		t.Fatalf("body = %q, want summary before metadata", body)
	}
}

// TestGraphExplorer_ToggleRaw_RendersJSON verifies raw inspector mode swaps markdown sections for JSON payload rendering.
func TestGraphExplorer_ToggleRaw_RendersJSON(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 40)
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		Limit:          10,
		IncludeSummary: true,
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"metadata": []map[string]any{{
					"latest_tag": "v1.2.3",
				}},
			},
		}),
	})

	explorer.toggleRaw()

	view := ansi.Strip(explorer.detail.View())
	if !strings.Contains(view, "\"latest_tag\": \"v1.2.3\"") {
		t.Fatalf("expected raw JSON detail view, got %q", view)
	}
}

// TestExplorerCodeLanguage verifies file-extension language inference for fenced code blocks.
func TestExplorerCodeLanguage(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name      string
		filePath  string
		blockKind string
		want      string
	}{
		{name: "go", filePath: "main.go", want: "go"},
		{name: "ts", filePath: "index.ts", want: "ts"},
		{name: "yaml", filePath: "config.yaml", want: "yaml"},
		{name: "unknown falls back", filePath: "README.txt", blockKind: "function", want: ""},
		{name: "kind fallback", filePath: "", blockKind: "markdown", want: "md"},
	}

	for _, tt := range tests {
		tt := tt
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()

			if got := explorerCodeLanguage(tt.filePath, tt.blockKind); got != tt.want {
				t.Fatalf("explorerCodeLanguage(%q, %q) = %q, want %q", tt.filePath, tt.blockKind, got, tt.want)
			}
		})
	}
}

// TestChatScreen_ExplorerInputAcceptsActionCharacters verifies explorer shortcuts do not hijack phrase entry in the footer composer.
func TestChatScreen_ExplorerInputAcceptsActionCharacters(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: newGraphExplorerState([]string{"local"}, "local"),
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusInput)

	screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("a")})

	if got := screen.textarea.Value(); got != "a" {
		t.Fatalf("textarea value = %q, want %q", got, "a")
	}
}

// TestChatScreen_ExplorerSearchResponsePreservesInputFocus verifies search responses keep the footer composer active for the next query.
func TestChatScreen_ExplorerSearchResponsePreservesInputFocus(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.searchGraphFn = func(req SearchRequest) (SearchResponse, error) {
		return SearchResponse{
			GraphRefs: req.GraphRefs,
			Results: []SearchResult{{
				GraphRef:    "local",
				ID:          "node-1",
				NodeType:    "block",
				ArtifactRef: "github.com/acme/project",
				Branch:      "main",
				FilePath:    "main.go",
				Summary:     "handles explorer search",
			}},
		}, nil
	}

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: newGraphExplorerState([]string{"local"}, "local"),
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusInput)
	screen.textarea.SetValue("needle")

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if cmd == nil {
		t.Fatalf("expected explorer submit command")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if screen.focus != chatFocusInput {
		t.Fatalf("focus = %v, want chatFocusInput", screen.focus)
	}

	screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("a")})
	if got := screen.textarea.Value(); got != "a" {
		t.Fatalf("textarea value after search = %q, want %q", got, "a")
	}
}

// TestGraphExplorerState_ViewHeightFitsConfiguredPane verifies explorer chrome reserves room for header rows instead of overflowing its assigned height.
func TestGraphExplorerState_ViewHeightFitsConfiguredPane(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 12)
	explorer.setNodeFull(NodeFullResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		NodeID:         "node-1",
		TraversalScope: "artifact",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"node": []map[string]any{{
					"id":         "node-1",
					"file_path":  "main.go",
					"block_kind": "function",
					"summary":    strings.Repeat("summary line ", 20),
					"content":    strings.Repeat("fmt.Println(\"hi\")\n", 20),
				}},
			},
		}),
	})

	if got := lipgloss.Height(explorer.View(true, false)); got > 12 {
		t.Fatalf("explorer view height = %d, want <= 12", got)
	}
}

// TestGraphExplorerState_ViewWidthFitsConfiguredPane verifies explorer chrome never renders wider than the assigned chat pane.
func TestGraphExplorerState_ViewWidthFitsConfiguredPane(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(221, 44)
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"projects": []map[string]any{
					{
						"id":           "github.com/acme/project/cmd/example",
						"artifact_ref": "github.com/acme/project",
						"branch":       "main",
						"block_kind":   "package",
						"summary":      strings.Repeat("summary line ", 12),
						"docstring":    strings.Repeat("docstring line ", 10),
					},
					{
						"id":           "github.com/acme/project/pkg/ping",
						"artifact_ref": "github.com/acme/project",
						"branch":       "main",
						"block_kind":   "package",
						"summary":      strings.Repeat("summary line ", 12),
						"docstring":    strings.Repeat("docstring line ", 10),
					},
				},
			},
		}),
	})

	if got := lipgloss.Width(explorer.View(true, false)); got > 221 {
		t.Fatalf("explorer view width = %d, want <= 221", got)
	}
}

// TestExplorerCompactSlashPath_DropsLeadingSegmentsFirst verifies structural scope labels preserve the meaningful tail by removing leading path segments first.
func TestExplorerCompactSlashPath_DropsLeadingSegmentsFirst(t *testing.T) {
	t.Parallel()

	if got := explorerCompactSlashPath("evanschultz/autent/SessionFilter", 22); got != "autent/SessionFilter" {
		t.Fatalf("explorerCompactSlashPath(...) = %q, want %q", got, "autent/SessionFilter")
	}
	if got := explorerCompactSlashPath("evanschultz/autent/SessionFilter", 14); got != "SessionFilter" {
		t.Fatalf("explorerCompactSlashPath(...) = %q, want %q", got, "SessionFilter")
	}
}

// TestGraphExplorerState_StructureNavInfersPackageRows verifies structural descent from a project labels package children as packages instead of generic blocks.
func TestGraphExplorerState_StructureNavInfersPackageRows(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"projects": []map[string]any{{
					"id":           "project:github.com/acme/project",
					"artifact_ref": "github.com/acme/project",
					"branch":       "main",
					"block_kind":   "project",
				}},
			},
		}),
	})

	context := graphExplorerNodeItem{
		graphRef:    "local",
		id:          "project:github.com/acme/project",
		artifactRef: "github.com/acme/project",
		branch:      "main",
		nodeType:    "project",
		label:       "project:github.com/acme/project",
	}
	explorer.setStructureNavigation(GraphNavResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		NodeID:      context.id,
		Results: []GraphNavItem{{
			ID:          "github.com/acme/project/app",
			ArtifactRef: "github.com/acme/project@main",
			Branch:      "main",
		}},
	}, "outbound", context, false)

	item, ok := explorer.selectedNode()
	if !ok {
		t.Fatalf("expected selected structural row")
	}
	if item.nodeType != "package" {
		t.Fatalf("nodeType = %q, want %q", item.nodeType, "package")
	}
}

// TestGraphExplorerState_RebuildList_GroupsAndFiltersStructureRows verifies scope browsing groups filtered rows by kind with counts.
func TestGraphExplorerState_RebuildList_GroupsAndFiltersStructureRows(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.listMode = graphExplorerListStructure
	explorer.structureItems = []graphExplorerNodeItem{
		{nodeType: "package", id: "github.com/acme/project/app", artifactRef: "github.com/acme/project", branch: "main", label: "app"},
		{nodeType: "package", id: "github.com/acme/project/internal/tooling", artifactRef: "github.com/acme/project", branch: "main", label: "tooling", internal: true},
		{nodeType: "function", blockKind: "function", id: "github.com/acme/project/app/Run", artifactRef: "github.com/acme/project", branch: "main", label: "Run", visibility: "public"},
		{nodeType: "function", blockKind: "function", id: "github.com/acme/project/app/helper", artifactRef: "github.com/acme/project", branch: "main", label: "helper", visibility: "private"},
		{nodeType: "function", blockKind: "function", id: "github.com/acme/project/app/TestRun", artifactRef: "github.com/acme/project", branch: "main", label: "TestRun", isTest: true},
	}

	explorer.rebuildList()

	items := explorer.list.Items()
	if len(items) != 5 {
		t.Fatalf("len(list items) = %d, want 5 visible grouped rows", len(items))
	}
	header, ok := items[0].(graphExplorerGroupItem)
	if !ok || header.Title() != "Packages (2)" {
		t.Fatalf("first item = %#v, want packages group header", items[0])
	}
	if _, ok := items[1].(graphExplorerNodeItem); !ok {
		t.Fatalf("second item should be a selectable package row")
	}
	header, ok = items[3].(graphExplorerGroupItem)
	if !ok || header.Title() != "Functions (1)" {
		t.Fatalf("fourth item = %#v, want functions group header", items[3])
	}
	if got, ok := explorer.selectedNode(); !ok || got.Title() != "app" {
		t.Fatalf("selected node = %#v (ok=%v), want first visible package row", got, ok)
	}
	for _, item := range items {
		node, ok := item.(graphExplorerNodeItem)
		if !ok {
			continue
		}
		if node.Title() == "helper" || node.Title() == "TestRun" {
			t.Fatalf("unexpected hidden scope row still visible: %#v", node)
		}
	}
}

// TestGraphExplorerState_NavigationRows_GroupAndHideTests verifies nav panes reuse grouped scope filtering and hide test-only rows by default.
func TestGraphExplorerState_NavigationRows_GroupAndHideTests(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.listMode = graphExplorerListNavigation
	explorer.navigation = &GraphNavResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		NodeID:      "github.com/acme/project/app/Run",
		Direction:   "inbound",
		Results: []GraphNavItem{
			{ID: "github.com/acme/project/app/RunCaller", ArtifactRef: "github.com/acme/project", Branch: "main", BlockKind: "func", TailSymbol: "RunCaller", Visibility: "public"},
			{ID: "github.com/acme/project/app/Service", ArtifactRef: "github.com/acme/project", Branch: "main", BlockKind: "struct", TailSymbol: "Service", Visibility: "public"},
			{ID: "github.com/acme/project/app/helper", ArtifactRef: "github.com/acme/project", Branch: "main", BlockKind: "func", TailSymbol: "helper", Visibility: "private"},
			{ID: "github.com/acme/project/app/TestRun", ArtifactRef: "github.com/acme/project", Branch: "main", BlockKind: "func", TailSymbol: "TestRun", Visibility: "public", IsTest: true},
		},
	}

	explorer.rebuildList()

	items := explorer.list.Items()
	if len(items) != 4 {
		t.Fatalf("len(list items) = %d, want 4 grouped nav rows after filtering", len(items))
	}
	if header, ok := items[0].(graphExplorerGroupItem); !ok || header.Title() != "Functions (1)" {
		t.Fatalf("first item = %#v, want functions group header", items[0])
	}
	if header, ok := items[2].(graphExplorerGroupItem); !ok || header.Title() != "Structs (1)" {
		t.Fatalf("third item = %#v, want structs group header", items[2])
	}
	for _, item := range items {
		node, ok := item.(graphExplorerNodeItem)
		if !ok {
			continue
		}
		if node.Title() == "TestRun" {
			t.Fatalf("unexpected hidden test nav row still visible: %#v", node)
		}
	}
}

// TestGraphExplorerState_StructureRowsExcludeInternal verifies the internal filter applies to scope browsing.
func TestGraphExplorerState_StructureRowsExcludeInternal(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.listMode = graphExplorerListStructure
	explorer.internalMode = graphExplorerSearchInternalModeExcludeInternal
	explorer.structureItems = []graphExplorerNodeItem{
		{nodeType: "package", id: "github.com/acme/project/app", artifactRef: "github.com/acme/project", branch: "main", label: "app"},
		{nodeType: "package", id: "github.com/acme/project/internal/tooling", artifactRef: "github.com/acme/project", branch: "main", label: "tooling", internal: true},
	}

	explorer.rebuildList()

	items := explorer.list.Items()
	if len(items) != 2 {
		t.Fatalf("len(list items) = %d, want 2 grouped rows with internal package hidden", len(items))
	}
	if header, ok := items[0].(graphExplorerGroupItem); !ok || header.Title() != "Packages (1)" {
		t.Fatalf("first item = %#v, want one visible package group header", items[0])
	}
	node, ok := items[1].(graphExplorerNodeItem)
	if !ok || node.Title() != "app" {
		t.Fatalf("visible package row = %#v, want app", items[1])
	}
}

// TestExplorerStructureItemsFromNav_PreservesFilterMetadata verifies scope-nav rows keep visibility and test metadata for local filtering.
func TestExplorerStructureItemsFromNav_PreservesFilterMetadata(t *testing.T) {
	t.Parallel()

	items := explorerStructureItemsFromNav(GraphNavResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		NodeID:      "github.com/acme/project/app",
		Snapshot:    7,
		Results: []GraphNavItem{{
			ID:          "github.com/acme/project/app/helper",
			ArtifactRef: "github.com/acme/project",
			Branch:      "main",
			BlockKind:   "function",
			TailSymbol:  "helper",
			Visibility:  "private",
			Internal:    true,
			IsTest:      true,
		}},
	}, "github.com/acme/project/app", "function")
	if len(items) != 1 {
		t.Fatalf("len(items) = %d, want 1", len(items))
	}
	if items[0].label != "helper" {
		t.Fatalf("label = %q, want %q", items[0].label, "helper")
	}
	if items[0].visibility != "private" || !items[0].internal || !items[0].isTest {
		t.Fatalf("item metadata = %#v, want preserved visibility/internal/test flags", items[0])
	}
	if items[0].sourceLabel != "" {
		t.Fatalf("sourceLabel = %q, want empty structure row label metadata", items[0].sourceLabel)
	}
}

// TestGraphExplorerNodeItem_DescriptionCompactsStructuralRows verifies scope rows drop redundant file and tail metadata.
func TestGraphExplorerNodeItem_DescriptionCompactsStructuralRows(t *testing.T) {
	t.Parallel()

	item := graphExplorerNodeItem{
		label:      "Config",
		filePath:   "app/service.go",
		nodeType:   "struct",
		tailSymbol: "Config",
	}

	got := item.Description()
	if strings.Contains(got, "app/service.go") {
		t.Fatalf("Description() = %q, want structural file path omitted", got)
	}
	if strings.Contains(got, "tail Config") {
		t.Fatalf("Description() = %q, want redundant tail omitted", got)
	}
	if !strings.Contains(got, "struct") {
		t.Fatalf("Description() = %q, want kind metadata", got)
	}
}

// TestGraphExplorerNodeItem_DescriptionKeepsSearchMetadata verifies non-structural rows still show file and tail metadata.
func TestGraphExplorerNodeItem_DescriptionKeepsSearchMetadata(t *testing.T) {
	t.Parallel()

	item := graphExplorerNodeItem{
		label:           "Config",
		filePath:        "app/service.go",
		nodeType:        "struct",
		tailSymbol:      "ConfigType",
		sourceLabel:     "search",
		descriptionMode: "search",
	}

	got := item.Description()
	if !strings.Contains(got, "app/service.go") {
		t.Fatalf("Description() = %q, want file path metadata", got)
	}
	if !strings.Contains(got, "tail ConfigType") {
		t.Fatalf("Description() = %q, want tail metadata", got)
	}
	if !strings.Contains(got, "struct") {
		t.Fatalf("Description() = %q, want kind metadata", got)
	}
}

// TestGraphExplorerNodeItem_DescriptionOmitsStructuralSummarySnippet verifies scope rows do not consume width with summary previews.
func TestGraphExplorerNodeItem_DescriptionOmitsStructuralSummarySnippet(t *testing.T) {
	t.Parallel()

	item := graphExplorerNodeItem{
		label:    "snapshot 2",
		nodeType: "project",
		summary:  "Hylla is a Go-first code ingestion and enrichment system.",
	}

	got := item.Description()
	if strings.Contains(got, "Hylla is a Go-first") {
		t.Fatalf("Description() = %q, want scope summary snippet omitted", got)
	}
	if !strings.Contains(got, "project") {
		t.Fatalf("Description() = %q, want kind metadata", got)
	}
}

// TestGraphExplorerNavigationRows_UseTailLabels verifies dependency/dependent rows title themselves with the final ID segment.
func TestGraphExplorerNavigationRows_UseTailLabels(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.navigation = &GraphNavResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/evanmschultz/hylla",
		Branch:      "main",
		NodeID:      "github.com/evanmschultz/hylla/internal/cli/Runner.Run",
		Direction:   "inbound",
		Results: []GraphNavItem{{
			ID:          "github.com/evanmschultz/hylla/internal/cli/preflightErrors",
			ArtifactRef: "github.com/evanmschultz/hylla",
			Branch:      "main",
			BlockKind:   "func",
		}},
	}
	explorer.listMode = graphExplorerListNavigation
	explorer.rebuildList()

	item, ok := explorer.list.Items()[1].(graphExplorerNodeItem)
	if !ok {
		t.Fatalf("expected graph explorer node item")
	}
	if got := item.Title(); got != "preflightErrors" {
		t.Fatalf("Title() = %q, want tail label", got)
	}
}

// TestGraphExplorerNodeItem_DescriptionOmitsStructuralBlockFilePath verifies block scope rows free width for higher-signal metadata.
func TestGraphExplorerNodeItem_DescriptionOmitsStructuralBlockFilePath(t *testing.T) {
	t.Parallel()

	item := graphExplorerNodeItem{
		label:    "Runner.Run",
		filePath: "internal/cli/runner.go",
		nodeType: "func",
		summary:  "Runs the CLI entrypoint.",
	}

	got := item.Description()
	if strings.Contains(got, "internal/cli/runner.go") {
		t.Fatalf("Description() = %q, want structural block file path omitted", got)
	}
	if !strings.Contains(got, "func") {
		t.Fatalf("Description() = %q, want kind metadata", got)
	}
}

// TestGraphExplorerNodeItem_DescriptionCompactsNavigationRows verifies nav rows omit file paths and relationship labels while retaining compact metadata.
func TestGraphExplorerNodeItem_DescriptionCompactsNavigationRows(t *testing.T) {
	t.Parallel()

	item := graphExplorerNodeItem{
		label:      "preflightErrors",
		filePath:   "internal/cli/preflight.go",
		blockKind:  "func",
		visibility: "private",
		internal:   true,
	}

	got := item.Description()
	if strings.Contains(got, "internal/cli/preflight.go") {
		t.Fatalf("Description() = %q, want navigation file path omitted", got)
	}
	if strings.Contains(got, "uses") || strings.Contains(got, "used by") {
		t.Fatalf("Description() = %q, want row-level relationship label omitted", got)
	}
	if !strings.Contains(got, "func") || !strings.Contains(got, "private") || !strings.Contains(got, "internal") {
		t.Fatalf("Description() = %q, want compact navigation metadata", got)
	}
}

// TestNewGraphExplorerState_DefaultNavDepthIsDirect verifies {} navigation defaults to one-hop direct neighbors.
func TestNewGraphExplorerState_DefaultNavDepthIsDirect(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	if explorer.navDepth != 1 {
		t.Fatalf("navDepth = %d, want 1", explorer.navDepth)
	}
}

// TestGraphExplorerState_RefreshDetailUsesCachedNodeFull verifies selected structural nodes render cached full-node detail instead of stale traversal payloads.
func TestGraphExplorerState_RefreshDetailUsesCachedNodeFull(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 24)
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"packages": []map[string]any{{
					"id":           "github.com/acme/project/app",
					"artifact_ref": "github.com/acme/project",
					"branch":       "main",
					"block_kind":   "package",
				}},
			},
		}),
	})
	explorer.setNodeFull(NodeFullResponse{
		GraphRef:       "local",
		ArtifactRef:    "github.com/acme/project",
		Branch:         "main",
		NodeID:         "github.com/acme/project/app",
		TraversalScope: "artifact",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"node": []map[string]any{{
					"id":           "github.com/acme/project/app",
					"artifact_ref": "github.com/acme/project",
					"branch":       "main",
					"file_path":    "app/service.go",
					"block_kind":   "package",
					"summary":      "App package summary.",
				}},
			},
		}),
	})

	explorer.refreshDetailFromSelection()

	if explorer.detailTitle != "Node detail" {
		t.Fatalf("detailTitle = %q, want %q", explorer.detailTitle, "Node detail")
	}
	if !strings.Contains(explorer.detailText, "App package summary.") {
		t.Fatalf("detailText = %q, want cached node.full content", explorer.detailText)
	}
	if !strings.Contains(explorer.detailRaw, "\"node\"") {
		t.Fatalf("detailRaw = %q, want node.full payload", explorer.detailRaw)
	}
}

// TestChatScreen_ExplorerSelectionAutoLoadsNodeFull verifies moving the explorer cursor requests full detail for the newly selected node.
func TestChatScreen_ExplorerSelectionAutoLoadsNodeFull(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	requested := []string{}
	requestedModes := []string{}
	service.nodeFullFn = func(req NodeFullRequest) (NodeFullResponse, error) {
		requested = append(requested, req.NodeID)
		requestedModes = append(requestedModes, req.DetailMode)
		return NodeFullResponse{
			GraphRef:       firstGraphRef(req.Scope.GraphRefs),
			ArtifactRef:    req.Scope.ArtifactRef,
			Branch:         req.Scope.Branch,
			NodeID:         req.NodeID,
			DetailMode:     req.DetailMode,
			TraversalScope: req.TraversalScope,
			Response: explorerTestRawMessage(t, map[string]any{
				"data": map[string]any{
					"node": []map[string]any{{
						"id":           req.NodeID,
						"artifact_ref": req.Scope.ArtifactRef,
						"branch":       req.Scope.Branch,
						"block_kind":   "package",
						"summary":      "full detail for " + req.NodeID,
					}},
				},
			}),
		}, nil
	}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 24)
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"packages": []map[string]any{
					{
						"id":           "github.com/acme/project/app",
						"artifact_ref": "github.com/acme/project",
						"branch":       "main",
						"block_kind":   "package",
					},
					{
						"id":           "github.com/acme/project/domain",
						"artifact_ref": "github.com/acme/project",
						"branch":       "main",
						"block_kind":   "package",
					},
				},
			},
		}),
	})

	store := newChatStore()
	store.add(&chatSession{
		ID:       graphExplorerSessionID,
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)
	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyDown})
	if cmd == nil {
		t.Fatalf("expected node.full request after selection change")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if got := slices.Clone(requested); len(got) != 1 || got[0] != "github.com/acme/project/domain" {
		t.Fatalf("requested node.full = %#v, want domain package", got)
	}
	if got := slices.Clone(requestedModes); len(got) != 1 || got[0] != graphExplorerNodeFullDetailModeNormal {
		t.Fatalf("requested node.full detail mode = %#v, want normal", got)
	}
	if explorer.detailTitle != "Node detail" {
		t.Fatalf("detailTitle = %q, want %q", explorer.detailTitle, "Node detail")
	}
	if !strings.Contains(explorer.detailText, "full detail for github.com/acme/project/domain") {
		t.Fatalf("detailText = %q, want full detail for selected node", explorer.detailText)
	}
}

// TestChatScreen_ExplorerSelectionAutoLoadsNodeFullRaw verifies raw inspector mode forwards the raw node.full request mode.
func TestChatScreen_ExplorerSelectionAutoLoadsNodeFullRaw(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	requestedModes := []string{}
	service.nodeFullFn = func(req NodeFullRequest) (NodeFullResponse, error) {
		requestedModes = append(requestedModes, req.DetailMode)
		return NodeFullResponse{
			GraphRef:       firstGraphRef(req.Scope.GraphRefs),
			ArtifactRef:    req.Scope.ArtifactRef,
			Branch:         req.Scope.Branch,
			NodeID:         req.NodeID,
			DetailMode:     req.DetailMode,
			TraversalScope: req.TraversalScope,
			Response: explorerTestRawMessage(t, map[string]any{
				"data": map[string]any{
					"node": []map[string]any{{
						"id":           req.NodeID,
						"artifact_ref": req.Scope.ArtifactRef,
						"branch":       req.Scope.Branch,
						"block_kind":   "package",
						"summary":      "raw detail for " + req.NodeID,
					}},
				},
			}),
		}, nil
	}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.showRaw = true
	store := newChatStore()
	store.add(&chatSession{
		ID:       graphExplorerSessionID,
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)
	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusExplorerList)

	cmd := screen.requestExplorerNodeFullWithFocus(store.activeSession(), graphExplorerNodeItem{
		graphRef:    "local",
		artifactRef: "github.com/acme/project",
		branch:      "main",
		id:          "github.com/acme/project/domain",
	}, true)
	if cmd == nil {
		t.Fatalf("expected node.full request for raw inspector mode")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if got := slices.Clone(requestedModes); len(got) != 1 || got[0] != graphExplorerNodeFullDetailModeRaw {
		t.Fatalf("requested node.full detail mode = %#v, want raw", got)
	}
}

// TestChatScreen_ExplorerOverviewAutoLoadsPreferredProjectNodeFull verifies overview responses request full detail for a restored project selection.
func TestChatScreen_ExplorerOverviewAutoLoadsPreferredProjectNodeFull(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	requested := []string{}
	service.nodeFullFn = func(req NodeFullRequest) (NodeFullResponse, error) {
		requested = append(requested, req.NodeID)
		return NodeFullResponse{
			GraphRef:       firstGraphRef(req.Scope.GraphRefs),
			ArtifactRef:    req.Scope.ArtifactRef,
			Branch:         req.Scope.Branch,
			NodeID:         req.NodeID,
			DetailMode:     req.DetailMode,
			TraversalScope: req.TraversalScope,
			Snapshot:       req.Snapshot,
			Response: explorerTestRawMessage(t, map[string]any{
				"data": map[string]any{
					"node": []map[string]any{{
						"id":           req.NodeID,
						"artifact_ref": req.Scope.ArtifactRef,
						"branch":       req.Scope.Branch,
						"block_kind":   "project",
						"summary":      "full detail for " + req.NodeID,
					}},
				},
			}),
		}, nil
	}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 24)
	projectID := "project:github.com/acme/project"
	explorer.setPreferredSelectionKey(explorerNodeCacheKey("local", "github.com/acme/project", "main", projectID, 2))

	store := newChatStore()
	session := &chatSession{
		ID:       graphExplorerSessionID,
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	}
	store.add(session)
	store.setActive(0)
	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)

	screen.beginExplorerRequest(session, "Loading artifact overview...")
	cmd := screen.handleExplorerResponse(explorerResponseMsg{
		SessionID: graphExplorerSessionID,
		RequestID: session.ExplorerPendingRequestID,
		Kind:      explorerResponseOverview,
		Overview: ArtifactOverviewResponse{
			GraphRef:    "local",
			ArtifactRef: "github.com/acme/project",
			Branch:      "main",
			Snapshot:    2,
			Response: explorerTestRawMessage(t, map[string]any{
				"data": map[string]any{
					"metadata": []map[string]any{{
						"artifact_ref": "github.com/acme/project",
					}},
					"projects": []map[string]any{{
						"id":             projectID,
						"artifact_ref":   "github.com/acme/project",
						"branch":         "main",
						"snapshot_start": 2,
						"block_kind":     "project",
					}},
				},
			}),
		},
	})
	if cmd == nil {
		t.Fatalf("expected node.full request after overview response")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if got := slices.Clone(requested); len(got) != 1 || got[0] != projectID {
		t.Fatalf("requested node.full = %#v, want project row", got)
	}
	if explorer.detailTitle != "Node detail" {
		t.Fatalf("detailTitle = %q, want Node detail", explorer.detailTitle)
	}
	if !strings.Contains(explorer.detailText, "full detail for "+projectID) {
		t.Fatalf("detailText = %q, want loaded project node detail", explorer.detailText)
	}
}

// TestChatScreen_ExplorerFooterHeightStable verifies the explorer footer keeps a fixed height even if the textarea model height drifts.
func TestChatScreen_ExplorerFooterHeightStable(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	store := newChatStore()
	store.add(&chatSession{
		ID:       graphExplorerSessionID,
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: newGraphExplorerState([]string{"local"}, "local"),
		Viewport: defaultViewport(),
	})
	store.setActive(0)
	screen := newChatScreen(service, store).(*chatScreen)
	screen.textarea.SetHeight(10)

	if got := screen.mainFooterInnerHeight(); got != explorerFooterInnerHeight {
		t.Fatalf("mainFooterInnerHeight() = %d, want %d", got, explorerFooterInnerHeight)
	}
}

// TestChatScreen_ExplorerBackWorksFromInputWhenEmpty verifies browser-back remains available from the empty explorer phrase input.
func TestChatScreen_ExplorerBackWorksFromInputWhenEmpty(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	store := newChatStore()
	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.setOverview(ArtifactOverviewResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		Response: explorerTestRawMessage(t, map[string]any{
			"data": map[string]any{
				"projects": []map[string]any{{
					"id":           "project:github.com/acme/project",
					"artifact_ref": "github.com/acme/project",
					"branch":       "main",
					"block_kind":   "project",
				}},
			},
		}),
	})
	explorer.setStructureNavigation(GraphNavResponse{
		GraphRef:    "local",
		ArtifactRef: "github.com/acme/project",
		Branch:      "main",
		NodeID:      "project:github.com/acme/project",
		Results: []GraphNavItem{{
			ID:          "github.com/acme/project/app",
			ArtifactRef: "github.com/acme/project@main",
			Branch:      "main",
		}},
	}, "outbound", graphExplorerNodeItem{
		graphRef:    "local",
		id:          "project:github.com/acme/project",
		artifactRef: "github.com/acme/project",
		branch:      "main",
		nodeType:    "project",
		label:       "project:github.com/acme/project",
	}, false)

	store.add(&chatSession{
		ID:       graphExplorerSessionID,
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)
	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusInput)

	screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune{'['}})

	if explorer.listMode != graphExplorerListStructure || len(explorer.structureHistory) != 0 {
		t.Fatalf("expected structural back navigation to pop locally")
	}
	if got := explorer.structureContextLabel(); got != "acme/project" {
		t.Fatalf("structureContextLabel() = %q, want %q", got, "acme/project")
	}
}

// TestGraphExplorerState_DetailViewportScrolls verifies long inspector content can be navigated with viewport key handling.
func TestGraphExplorerState_DetailViewportScrolls(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 16)
	explorer.detailText = "## Detail\n\n```text\n" + strings.Repeat("line\n", 80) + "```"
	explorer.refreshDetailViewport(true)

	initialOffset := explorer.detail.YOffset
	updated, _ := explorer.detail.Update(tea.KeyMsg{Type: tea.KeyDown})
	explorer.detail = updated

	if explorer.detail.YOffset <= initialOffset {
		t.Fatalf("detail viewport did not scroll: before=%d after=%d", initialOffset, explorer.detail.YOffset)
	}
}

// TestGraphExplorerState_DetailViewportScrollSurvivesResize verifies explorer detail scroll offset is preserved across layout-only refreshes.
func TestGraphExplorerState_DetailViewportScrollSurvivesResize(t *testing.T) {
	t.Parallel()

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.SetSize(100, 16)
	explorer.detailText = "## Detail\n\n```text\n" + strings.Repeat("line\n", 80) + "```"
	explorer.refreshDetailViewport(true)
	applyViewportScrollKey(&explorer.detail, tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("f")})
	before := explorer.detail.YOffset

	explorer.SetSize(96, 16)

	if explorer.detail.YOffset < before {
		t.Fatalf("detail viewport offset shrank across resize: before=%d after=%d", before, explorer.detail.YOffset)
	}
}

// TestGraphExplorerNodeItem_Description_UsesGoFuncLabel verifies row metadata keeps the Go-native func label.
func TestGraphExplorerNodeItem_Description_UsesGoFuncLabel(t *testing.T) {
	t.Parallel()

	item := graphExplorerNodeItem{
		nodeType:    explorerStructuralNodeType("", "func"),
		blockKind:   "func",
		visibility:  "public",
		internal:    true,
		label:       "Run",
		artifactRef: "github.com/acme/project",
		branch:      "main",
	}

	got := item.Description()
	if !strings.Contains(got, "func") {
		t.Fatalf("Description() = %q, want func label", got)
	}
	if strings.Contains(got, "function") {
		t.Fatalf("Description() = %q, should not rewrite func to function", got)
	}
}

// TestChatScreen_HandleScrollableViewportKey_ChatViewport verifies vi-style scrolling also applies to regular chat transcripts.
func TestChatScreen_HandleScrollableViewportKey_ChatViewport(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Kind:     chatKindGraph,
		Viewport: viewport.New(32, 6),
	})
	store.setActive(0)
	store.activeSession().Viewport.SetContent(strings.Repeat("line\n", 120))

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 24)
	screen.setFocus(chatFocusViewport)

	initialOffset := store.activeSession().Viewport.YOffset
	if !screen.handleScrollableViewportKey(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("j")}) {
		t.Fatalf("expected chat viewport scroll key to be handled")
	}
	if store.activeSession().Viewport.YOffset <= initialOffset {
		t.Fatalf("chat viewport did not scroll down: before=%d after=%d", initialOffset, store.activeSession().Viewport.YOffset)
	}
}

// TestChatScreen_ApplyProcessLogFilter_PreservesOffset verifies log redraws do not jump back to the top when the user is not pinned to bottom.
func TestChatScreen_ApplyProcessLogFilter_PreservesOffset(t *testing.T) {
	t.Parallel()

	screen := newChatScreen(newStubServiceForTUI(t), newChatStore()).(*chatScreen)
	screen.SetSize(100, 24)
	screen.rawProcessLogLines = strings.Split(strings.TrimSpace(strings.Repeat("line\n", 120)), "\n")
	screen.applyProcessLogFilter(true)
	applyViewportScrollKey(&screen.logView, tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("u")})
	before := screen.logView.YOffset

	screen.applyProcessLogFilter(false)

	if screen.logView.YOffset < before {
		t.Fatalf("log viewport offset shrank across redraw: before=%d after=%d", before, screen.logView.YOffset)
	}
}

// firstGraphRef returns the first graph ref from one request for compact explorer tests.
func firstGraphRef(graphRefs []string) string {
	if len(graphRefs) == 0 {
		return ""
	}
	return graphRefs[0]
}
