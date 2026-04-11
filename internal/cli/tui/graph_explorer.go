// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"encoding/json"
	"fmt"
	"io"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/charmbracelet/bubbles/list"
	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/lipgloss"
)

const (
	// modalIDExplorerSettings identifies the explorer settings modal.
	modalIDExplorerSettings = "explorer-settings"
	// modalIDExplorerActions identifies the explorer action modal.
	modalIDExplorerActions = "explorer-actions"
)

const (
	// graphExplorerDefaultLimit is the default result cap for explorer queries.
	graphExplorerDefaultLimit = 10
	// explorerHeaderLineCount reserves the explorer status rows above the split panes.
	explorerHeaderLineCount = 2
)

const (
	graphExplorerSearchVisibilityModePublicOnly     = "public_only"
	graphExplorerSearchVisibilityModeIncludePrivate = "include_private"
	graphExplorerSearchTestModeHideTests            = "hide_tests"
	graphExplorerSearchTestModeIncludeTests         = "include_tests"
	graphExplorerSearchInternalModeIncludeInternal  = "include_internal"
	graphExplorerSearchInternalModeOnlyInternal     = "only_internal"
	graphExplorerSearchInternalModeExcludeInternal  = "exclude_internal"
	graphExplorerSearchIDModeTailSymbol             = "tail_symbol"
	graphExplorerSearchIDModeExactFullID            = "exact_full_id"
	graphExplorerNodeFullDetailModeNormal           = "normal"
	graphExplorerNodeFullDetailModeRaw              = "raw"
)

// normalizeGraphExplorerNodeFullDetailMode resolves the node-full detail mode in the TUI package.
func normalizeGraphExplorerNodeFullDetailMode(value string) string {
	switch strings.TrimSpace(value) {
	case graphExplorerNodeFullDetailModeRaw:
		return graphExplorerNodeFullDetailModeRaw
	default:
		return graphExplorerNodeFullDetailModeNormal
	}
}

// graphExplorerListMode identifies which dataset is currently rendered in the explorer list pane.
type graphExplorerListMode string

const (
	// graphExplorerListArtifacts renders browsable artifact rows.
	graphExplorerListArtifacts graphExplorerListMode = "artifacts"
	// graphExplorerListStructure renders one structural browser frontier.
	graphExplorerListStructure graphExplorerListMode = "structure"
	// graphExplorerListSearch renders search result rows.
	graphExplorerListSearch graphExplorerListMode = "search"
	// graphExplorerListReferences renders flattened refs.find rows.
	graphExplorerListReferences graphExplorerListMode = "references"
	// graphExplorerListNavigation renders flattened graph.nav rows.
	graphExplorerListNavigation graphExplorerListMode = "navigation"
)

// graphExplorerSearchMode identifies the active phrase-first search strategy.
type graphExplorerSearchMode string

const (
	// graphExplorerSearchKeyword runs keyword-only search.
	graphExplorerSearchKeyword graphExplorerSearchMode = "keyword"
	// graphExplorerSearchVector runs vector-only search.
	graphExplorerSearchVector graphExplorerSearchMode = "vector"
	// graphExplorerSearchHybrid runs hybrid keyword plus vector search.
	graphExplorerSearchHybrid graphExplorerSearchMode = "hybrid"
)

// String renders the user-facing search-mode label.
func (m graphExplorerSearchMode) String() string {
	switch m {
	case graphExplorerSearchVector:
		return "vector"
	case graphExplorerSearchHybrid:
		return "hybrid"
	default:
		return "keyword"
	}
}

// next returns the next search mode in the explorer cycle.
func (m graphExplorerSearchMode) next() graphExplorerSearchMode {
	switch m {
	case graphExplorerSearchKeyword:
		return graphExplorerSearchVector
	case graphExplorerSearchVector:
		return graphExplorerSearchHybrid
	default:
		return graphExplorerSearchKeyword
	}
}

// searchTypes returns the MCP search source list for the active search mode.
func (m graphExplorerSearchMode) searchTypes() []string {
	switch m {
	case graphExplorerSearchVector:
		return []string{"vector"}
	case graphExplorerSearchHybrid:
		return []string{"keyword", "vector"}
	default:
		return []string{"keyword"}
	}
}

// graphExplorerKeywordFields stores keyword field toggles for explorer search.
type graphExplorerKeywordFields struct {
	Summary   bool
	Docstring bool
	Content   bool
}

// defaultGraphExplorerKeywordFields returns the default keyword field selection.
func defaultGraphExplorerKeywordFields() graphExplorerKeywordFields {
	return graphExplorerKeywordFields{
		Summary:   true,
		Docstring: true,
		Content:   true,
	}
}

// list returns the enabled keyword field names in stable order.
func (f graphExplorerKeywordFields) list() []string {
	fields := make([]string, 0, 3)
	if f.Summary {
		fields = append(fields, "summary")
	}
	if f.Docstring {
		fields = append(fields, "docstring")
	}
	if f.Content {
		fields = append(fields, "content")
	}
	if len(fields) == 0 {
		return []string{"docstring"}
	}
	return fields
}

// toggle flips one named keyword field.
func (f *graphExplorerKeywordFields) toggle(name string) {
	if f == nil {
		return
	}
	switch strings.TrimSpace(name) {
	case "summary":
		f.Summary = !f.Summary
	case "content":
		f.Content = !f.Content
	default:
		f.Docstring = !f.Docstring
	}
	if !f.Summary && !f.Docstring && !f.Content {
		f.Docstring = true
	}
}

// label renders a compact keyword field summary.
func (f graphExplorerKeywordFields) label() string {
	return strings.Join(f.list(), "/")
}

// graphExplorerState stores one in-memory graph exploration session.
type graphExplorerState struct {
	width                    int
	height                   int
	availableGraphs          []string
	activeGraphRef           string
	searchMode               graphExplorerSearchMode
	visibilityMode           string
	testMode                 string
	internalMode             string
	idSearchMode             string
	keywordFields            graphExplorerKeywordFields
	vectorField              string
	nodeType                 string
	limit                    int
	refsDirection            string
	refsScope                string
	navEdge                  string
	navDirection             string
	navScope                 string
	navDepth                 int
	artifactPin              ArtifactListItem
	pinActive                bool
	listMode                 graphExplorerListMode
	list                     list.Model
	detail                   viewport.Model
	renderer                 markdownRenderer
	artifacts                []ArtifactListItem
	search                   *SearchResponse
	searchResults            []SearchResult
	references               *RefsFindResponse
	navigation               *GraphNavResponse
	overview                 *ArtifactOverviewResponse
	nodeFull                 *NodeFullResponse
	nodeFullCache            map[string]NodeFullResponse
	structureItems           []graphExplorerNodeItem
	structureRoot            ArtifactListItem
	lineageSnapshot          int64
	structureLabel           string
	structureContext         *graphExplorerNodeItem
	structureExitMode        graphExplorerListMode
	structureHistory         []graphExplorerStructureLevel
	referencesRoot           *graphExplorerNodeItem
	graphEntry               *graphExplorerListSnapshot
	graphRoot                *graphExplorerNodeItem
	detailTitle              string
	detailText               string
	detailRaw                string
	pendingNodeFullKey       string
	showRaw                  bool
	settingsChoice           int
	actionChoice             int
	lastQuery                string
	summarySuppressedByScope bool
	preferredSelectionKey    string
	preferredDetailOffset    int
	preferredDetailSelection string
	hasPreferredDetailOffset bool
	refreshDescendRepoRoot   bool
	detailRenderKey          string
	detailRenderValue        string
}

const (
	// explorerNodeTypeRepo identifies one repo-lineage root row in structural mode.
	explorerNodeTypeRepo = "repo"
)

// graphExplorerStructureLevel stores one in-memory structural frontier so "[" can pop locally.
type graphExplorerStructureLevel struct {
	items        []graphExplorerNodeItem
	root         ArtifactListItem
	label        string
	context      *graphExplorerNodeItem
	selectionKey string
}

// graphExplorerListSnapshot stores one prior explorer dataset and cursor target.
type graphExplorerListSnapshot struct {
	mode              graphExplorerListMode
	selectionKey      string
	detailOffset      int
	structureRoot     ArtifactListItem
	structureLabel    string
	structureContext  *graphExplorerNodeItem
	structureItems    []graphExplorerNodeItem
	structureHistory  []graphExplorerStructureLevel
	structureExitMode graphExplorerListMode
	lineageSnapshot   int64
}

// graphExplorerArtifactItem backs the explorer artifact browser list.
type graphExplorerArtifactItem struct {
	artifact ArtifactListItem
}

// Title renders the primary artifact browser label.
func (i graphExplorerArtifactItem) Title() string {
	label := explorerArtifactRefLabel(i.artifact.ArtifactRef, i.artifact.Branch)
	if label == "" {
		label = "<artifact>"
	}
	return label
}

// Description renders secondary artifact metadata for the browser list.
func (i graphExplorerArtifactItem) Description() string {
	parts := make([]string, 0, 2)
	if mode := explorerEnrichmentModeLabel(i.artifact.EnrichmentMode); mode != "" {
		parts = append(parts, mode)
	}
	if status := strings.TrimSpace(i.artifact.EnrichmentStatus); status != "" {
		parts = append(parts, status)
	}
	return strings.Join(parts, "  •  ")
}

// FilterValue returns the filter corpus for the artifact browser row.
func (i graphExplorerArtifactItem) FilterValue() string {
	return strings.TrimSpace(i.Title() + " " + i.Description())
}

// graphExplorerGroupItem renders one synthesized structural group header with a filtered row count.
type graphExplorerGroupItem struct {
	title       string
	filterValue string
}

// Title renders the group header title.
func (i graphExplorerGroupItem) Title() string {
	return strings.TrimSpace(i.title)
}

// Description keeps group headers visually compact inside the scope browser.
func (i graphExplorerGroupItem) Description() string {
	return ""
}

// FilterValue returns the group filter corpus so fuzzy filtering can preserve matching headers.
func (i graphExplorerGroupItem) FilterValue() string {
	return strings.TrimSpace(i.filterValue)
}

// graphExplorerNodeItem backs search, refs, and graph-nav list rows.
type graphExplorerNodeItem struct {
	graphRef         string
	id               string
	artifactRef      string
	branch           string
	parentID         string
	filePath         string
	blockKind        string
	tailSymbol       string
	nodeType         string
	visibility       string
	internal         bool
	isTest           bool
	snapshotStart    int64
	snapshotEnd      int64
	versionStart     int64
	versionSemverStr string
	latestCommit     string
	summary          string
	docstring        string
	label            string
	sourceLabel      string
	descriptionMode  string
}

// Title renders the primary node row label.
func (i graphExplorerNodeItem) Title() string {
	if label := strings.TrimSpace(i.label); label != "" {
		return label
	}
	if filePath := strings.TrimSpace(i.filePath); filePath != "" {
		return filePath
	}
	return strings.TrimSpace(i.id)
}

// Description renders secondary node metadata and snippet text.
func (i graphExplorerNodeItem) Description() string {
	parts := make([]string, 0, 6)
	source := strings.TrimSpace(i.sourceLabel)
	searchMode := strings.EqualFold(strings.TrimSpace(i.descriptionMode), "search")
	if searchMode && source != "" {
		parts = append(parts, source)
	}
	if filePath := strings.TrimSpace(i.filePath); searchMode && filePath != "" && filePath != strings.TrimSpace(i.label) {
		parts = append(parts, shortCompactPathValue(filePath, 32))
	}
	if kind := strings.TrimSpace(i.nodeType); kind != "" {
		parts = append(parts, kind)
	} else if kind := strings.TrimSpace(i.blockKind); kind != "" {
		parts = append(parts, kind)
	}
	if tail := strings.TrimSpace(i.tailSymbol); searchMode && tail != strings.TrimSpace(i.id) && tail != strings.TrimSpace(i.label) {
		parts = append(parts, "tail "+tail)
	}
	if visibility := strings.TrimSpace(i.visibility); visibility != "" {
		parts = append(parts, visibility)
	}
	if i.internal {
		parts = append(parts, "internal")
	}
	if i.isTest {
		parts = append(parts, "test")
	}
	if searchMode {
		snippet := strings.TrimSpace(i.summary)
		if snippet == "" {
			snippet = strings.TrimSpace(i.docstring)
		}
		if snippet != "" {
			parts = append(parts, truncateExplorerSnippet(snippet, 84))
		}
	}
	return strings.Join(parts, "  •  ")
}

// FilterValue returns the filter corpus for the node row.
func (i graphExplorerNodeItem) FilterValue() string {
	return strings.TrimSpace(strings.Join([]string{
		i.Title(),
		i.Description(),
		i.artifactRef,
		i.branch,
		i.id,
		i.tailSymbol,
		i.visibility,
		fmt.Sprintf("%t", i.internal),
		fmt.Sprintf("%t", i.isTest),
	}, " "))
}

// graphExplorerListDelegate customizes explorer list rendering so structural group headers are visually distinct.
type graphExplorerListDelegate struct {
	delegate list.DefaultDelegate
}

// newGraphExplorerListDelegate builds the explorer list delegate with one shared default row renderer.
func newGraphExplorerListDelegate() graphExplorerListDelegate {
	return graphExplorerListDelegate{delegate: list.NewDefaultDelegate()}
}

// Height reports the list row height.
func (d graphExplorerListDelegate) Height() int {
	return d.delegate.Height()
}

// Spacing reports the delegate row spacing.
func (d graphExplorerListDelegate) Spacing() int {
	return d.delegate.Spacing()
}

// Update forwards row-level updates to the wrapped default delegate.
func (d graphExplorerListDelegate) Update(msg tea.Msg, model *list.Model) tea.Cmd {
	return d.delegate.Update(msg, model)
}

// Render draws either a synthesized group header or a normal explorer row.
func (d graphExplorerListDelegate) Render(w io.Writer, model list.Model, index int, item list.Item) {
	if group, ok := item.(graphExplorerGroupItem); ok {
		style := subtleStyle().Bold(true).PaddingLeft(1)
		if index == model.Index() {
			style = selectedOptionStyle().PaddingLeft(1)
		}
		_, _ = fmt.Fprint(w, style.Render(group.Title()))
		return
	}
	d.delegate.Render(w, model, index, item)
}

// cacheKey renders one stable node.full cache key for the selected node identity.
func (i graphExplorerNodeItem) cacheKey() string {
	return explorerNodeCacheKey(i.graphRef, i.artifactRef, i.branch, i.id, i.snapshotStart)
}

// explorerNodeCacheKey renders one stable node.full cache key.
func explorerNodeCacheKey(graphRef string, artifactRef string, branch string, nodeID string, snapshotStart int64) string {
	return strings.TrimSpace(strings.Join([]string{
		strings.TrimSpace(graphRef),
		strings.TrimSpace(artifactRef),
		strings.TrimSpace(branch),
		strings.TrimSpace(nodeID),
		fmt.Sprintf("%d", snapshotStart),
	}, "|"))
}

// explorerNodeFullCacheKey renders one stable node.full cache key for the selected node identity and detail mode.
func explorerNodeFullCacheKey(graphRef string, artifactRef string, branch string, nodeID string, detailMode string, snapshotStart int64) string {
	return strings.TrimSpace(strings.Join([]string{
		strings.TrimSpace(graphRef),
		strings.TrimSpace(artifactRef),
		strings.TrimSpace(branch),
		strings.TrimSpace(nodeID),
		strings.TrimSpace(detailMode),
		fmt.Sprintf("%d", snapshotStart),
	}, "|"))
}

// explorerArtifactSelectionKey renders one stable artifact-row selection key.
func explorerArtifactSelectionKey(item ArtifactListItem) string {
	return strings.TrimSpace(strings.Join([]string{
		strings.TrimSpace(item.GraphRef),
		strings.TrimSpace(item.ArtifactRef),
		strings.TrimSpace(item.Branch),
	}, "|"))
}

// newGraphExplorerState constructs one explorer session with default search controls.
func newGraphExplorerState(graphRefs []string, defaultGraph string) *graphExplorerState {
	graphRefs = dedupeExplorerStrings(graphRefs)
	activeGraph := strings.TrimSpace(defaultGraph)
	if activeGraph == "" && len(graphRefs) > 0 {
		activeGraph = graphRefs[0]
	}
	explorerList := list.New([]list.Item{}, newGraphExplorerListDelegate(), 0, 0)
	explorerList.Title = "Artifacts"
	explorerList.SetShowStatusBar(false)
	explorerList.SetShowHelp(false)
	explorerList.SetShowFilter(true)
	explorerList.SetShowPagination(false)
	explorerList.SetFilteringEnabled(true)
	explorerList.DisableQuitKeybindings()
	explorerList.KeyMap.Filter.SetKeys("ctrl+f")
	explorerList.KeyMap.Filter.SetHelp("ctrl+f", "filter")
	explorerList.FilterInput.Prompt = "Filter (fzf-style): "
	explorerList.FilterInput.Placeholder = "Press ctrl+f to fuzzy-find rows"
	explorerList.FilterInput.CharLimit = 512
	explorerList.SetFilterState(list.Unfiltered)
	explorerList.Styles.Title = selectedOptionStyle().Padding(0, 1)
	explorerList.Styles.NoItems = bulletStyle()

	state := &graphExplorerState{
		availableGraphs:   graphRefs,
		activeGraphRef:    activeGraph,
		searchMode:        graphExplorerSearchKeyword,
		visibilityMode:    graphExplorerSearchVisibilityModePublicOnly,
		testMode:          graphExplorerSearchTestModeHideTests,
		internalMode:      graphExplorerSearchInternalModeIncludeInternal,
		idSearchMode:      graphExplorerSearchIDModeTailSymbol,
		keywordFields:     defaultGraphExplorerKeywordFields(),
		vectorField:       "summary",
		nodeType:          "block",
		limit:             graphExplorerDefaultLimit,
		refsDirection:     "inbound",
		refsScope:         "artifact",
		navEdge:           "code.depends_on",
		navDirection:      "outbound",
		navScope:          "artifact",
		navDepth:          1,
		listMode:          graphExplorerListArtifacts,
		structureExitMode: graphExplorerListArtifacts,
		list:              explorerList,
		detail:            viewport.New(0, 0),
		nodeFullCache:     make(map[string]NodeFullResponse),
	}
	state.detail.MouseWheelEnabled = true
	state.detail.MouseWheelDelta = 3
	state.rebuildList()
	state.refreshDetailFromSelection()
	return state
}

// inputPlaceholder returns the active explorer prompt placeholder.
func (e *graphExplorerState) inputPlaceholder() string {
	if e == nil {
		return "Search phrase..."
	}
	if e.pinActive {
		return "Search inside pinned artifact..."
	}
	if _, ok := e.effectiveSearchArtifact(); ok {
		return "Search inside selected artifact..."
	}
	return "Search phrase..."
}

// footerStatus renders the current explorer scope and search settings.
func (e *graphExplorerState) footerStatus() string {
	if e == nil {
		return ""
	}
	parts := []string{
		"search " + e.searchModeLabel(),
		"scope " + e.searchScopeLabel(),
		"graph " + e.graphScopeLabel(),
		"vis " + e.effectiveVisibilityMode(),
		"tests " + e.effectiveTestMode(),
		"internal " + e.effectiveInternalMode(),
		"id " + e.effectiveIDSearchMode(),
		"refs " + strings.TrimSpace(defaultExplorerValue(e.refsDirection, "inbound")) + "/" + strings.TrimSpace(defaultExplorerValue(e.refsScope, "artifact")),
		"nav " + strings.ToLower(graphNavigationLabel(strings.TrimSpace(e.navDirection))) + "/" + strings.TrimSpace(defaultExplorerValue(e.navEdge, "code.depends_on")) + fmt.Sprintf("/d%d", e.navDepth),
		fmt.Sprintf("limit %d", e.limit),
	}
	if e.listMode != "" {
		parts = append(parts, "list "+string(e.listMode))
	}
	if filter := e.filterLabel(); filter != "" {
		parts = append(parts, "filter "+filter)
	}
	if e.pinActive {
		parts = append(parts, "artifact "+e.artifactPinLabel())
	} else if _, ok := e.selectedSearchArtifact(); ok {
		parts = append(parts, "artifact "+e.currentArtifactLabel())
	}
	if e.listMode == graphExplorerListStructure {
		if label := strings.TrimSpace(e.structureArtifactLabel()); label != "" {
			parts = append(parts, "browse "+label)
		}
	}
	if e.showRaw {
		parts = append(parts, "raw on")
	}
	if query := strings.TrimSpace(e.lastQuery); query != "" {
		parts = append(parts, "last "+truncateExplorerSnippet(query, 48))
	}
	return strings.Join(parts, "  •  ")
}

// searchModeLabel renders the current search mode with its effective scope.
func (e *graphExplorerState) searchModeLabel() string {
	if e == nil {
		return "keyword"
	}
	label := e.searchMode.String()
	if _, ok := e.effectiveSearchArtifact(); ok {
		return label + " (artifact)"
	}
	return label + " (graph)"
}

// searchScopeLabel renders the effective search scope for the current explorer state.
func (e *graphExplorerState) searchScopeLabel() string {
	if e == nil {
		return "<none>"
	}
	if e.pinActive {
		return "pinned artifact"
	}
	if _, ok := e.effectiveSearchArtifact(); ok {
		return "selected artifact"
	}
	return "selected graph"
}

// requiresArtifactSearchScope reports whether the current search settings need one artifact scope.
func (e *graphExplorerState) requiresArtifactSearchScope() bool {
	if e == nil {
		return false
	}
	return e.searchMode != graphExplorerSearchKeyword || e.keywordFields.Summary
}

// filterLabel renders the current visible-row filter when one is active.
func (e *graphExplorerState) filterLabel() string {
	if e == nil {
		return ""
	}
	value := strings.TrimSpace(e.list.FilterValue())
	if value == "" {
		return ""
	}
	return truncateExplorerSnippet(value, 32)
}

// keywordSummaryLabel renders the summary-field setting with scope guidance.
func (e *graphExplorerState) keywordSummaryLabel() string {
	if e == nil {
		return "off"
	}
	if e.keywordFields.Summary {
		return "on"
	}
	if _, ok := e.selectedSearchArtifact(); ok {
		return "off"
	}
	return "off (select or pin artifact)"
}

// vectorFieldLabel renders the vector-field setting with scope guidance.
func (e *graphExplorerState) vectorFieldLabel() string {
	if e == nil {
		return "summary"
	}
	label := defaultExplorerValue(e.vectorField, "summary")
	if _, ok := e.selectedSearchArtifact(); ok {
		return label
	}
	return label + " (select or pin artifact)"
}

// selectedSearchArtifact resolves the artifact scope implied by the current explorer state.
func (e *graphExplorerState) selectedSearchArtifact() (ArtifactListItem, bool) {
	if e == nil {
		return ArtifactListItem{}, false
	}
	if e.pinActive {
		return e.artifactPin, true
	}
	if item, ok := e.selectedArtifact(); ok {
		return item, true
	}
	if item, ok := e.selectedNode(); ok && strings.TrimSpace(item.artifactRef) != "" {
		return explorerArtifactFromNode(item), true
	}
	return ArtifactListItem{}, false
}

// effectiveSearchArtifact resolves the artifact scope actually used for the next search request.
func (e *graphExplorerState) effectiveSearchArtifact() (ArtifactListItem, bool) {
	if e == nil {
		return ArtifactListItem{}, false
	}
	if e.pinActive {
		return e.artifactPin, true
	}
	if !e.requiresArtifactSearchScope() {
		return ArtifactListItem{}, false
	}
	return e.selectedSearchArtifact()
}

// headerLine renders the primary explorer context strip above the split panes.
func (e *graphExplorerState) headerLine() string {
	if e == nil {
		return ""
	}
	if e.inGraphMode() && e.navigation != nil {
		rootLabel := explorerNodeTailLabel(strings.TrimSpace(e.navigation.NodeID), strings.TrimSpace(e.navigation.ArtifactRef), strings.TrimSpace(e.navigation.Branch))
		parts := []string{
			graphNavigationContextLabel(strings.TrimSpace(e.navigation.Direction), rootLabel),
			"Edge " + defaultExplorerValue(strings.TrimSpace(e.navigation.Edge), "code.depends_on"),
			"Scope " + defaultExplorerValue(strings.TrimSpace(e.navigation.TraversalScope), "artifact"),
		}
		if filter := e.filterLabel(); filter != "" {
			parts = append(parts, "Filter "+filter)
		}
		return strings.Join(parts, "  •  ")
	}
	if e.listMode == graphExplorerListStructure {
		scopeLabel := e.structureContextLabel()
		artifactLabel := e.structureArtifactLabel()
		if e.width > 0 {
			artifactLabel = e.structureArtifactLabelWithinWidth(max(12, min(28, e.width/5)))
		}
		graphPart := "Graph " + e.graphScopeLabel()
		artifactPart := "Artifact " + defaultExplorerValue(strings.TrimSpace(artifactLabel), "<none>")
		filterPart := ""
		if filter := e.filterLabel(); filter != "" {
			filterPart = "Filter " + filter
		}
		if e.width > 0 {
			reserve := len([]rune("Scope ")) + len([]rune(graphPart)) + len([]rune(artifactPart)) + 8
			if filterPart != "" {
				reserve += len([]rune(filterPart)) + 4
			}
			scopeLabel = e.structureContextLabelWithinWidth(max(12, e.width-reserve))
		}
		scope := defaultExplorerValue(strings.TrimSpace(scopeLabel), "<none>")
		parts := []string{
			"Scope " + scope,
			graphPart,
			artifactPart,
		}
		if filterPart != "" {
			parts = append(parts, filterPart)
		}
		return strings.Join(parts, "  •  ")
	}
	parts := []string{
		"Search " + e.searchModeLabel(),
		"Graph " + e.graphScopeLabel(),
		"Node " + strings.TrimSpace(defaultExplorerValue(e.nodeType, "block")),
		"Fields " + e.keywordFields.label(),
	}
	if e.pinActive {
		parts = append(parts, "Pin "+e.artifactPinLabel())
	} else if _, ok := e.selectedSearchArtifact(); ok {
		parts = append(parts, "Selected "+e.currentArtifactLabel())
	} else {
		parts = append(parts, "Pin none")
	}
	if filter := e.filterLabel(); filter != "" {
		parts = append(parts, "Filter "+filter)
	}
	return strings.Join(parts, "  •  ")
}

// subHeaderLine renders the secondary explorer instruction strip.
func (e *graphExplorerState) subHeaderLine() string {
	if e == nil {
		return ""
	}
	if e.inGraphMode() && e.navigation != nil {
		parts := []string{}
		if item, ok := e.selectedNode(); ok {
			parts = append(parts, "Selected "+defaultExplorerValue(item.Title(), "<node>"))
		}
		parts = append(parts, "enter detail", "{ dependents", "} dependencies", "esc return", "/ search", "ctrl+o settings", "a actions")
		return strings.Join(parts, "  •  ")
	}
	if e.listMode == graphExplorerListStructure {
		parts := []string{}
		if item, ok := e.selectedNode(); ok {
			parts = append(parts, "Selected "+defaultExplorerValue(item.Title(), "<node>"))
		} else if label := strings.TrimSpace(e.structureContextLabel()); label != "" {
			if e.width > 0 {
				label = strings.TrimSpace(e.structureContextLabelWithinWidth(max(18, e.width/3)))
			}
			parts = append(parts, "Selected "+label)
		}
		parts = append(parts, "enter detail", "[ up", "] down", "{ dependents", "} dependencies", "/ search", "ctrl+o settings", "a actions")
		return strings.Join(parts, "  •  ")
	}
	parts := []string{
		"enter detail",
		"tab panes",
		"/ search",
		"ctrl+o settings",
		"a actions",
	}
	if _, ok := e.selectedNode(); ok {
		parts = append(parts, "{ dependents", "} dependencies")
	}
	return strings.Join(parts, "  •  ")
}

// applySearchScopeRules keeps explorer search state legal for graph-wide usage.
func (e *graphExplorerState) applySearchScopeRules() {
	if e == nil {
		return
	}
	if _, ok := e.selectedSearchArtifact(); ok {
		if e.summarySuppressedByScope {
			e.keywordFields.Summary = defaultGraphExplorerKeywordFields().Summary
			e.summarySuppressedByScope = false
		}
		return
	}
	e.searchMode = graphExplorerSearchKeyword
	if e.keywordFields.Summary {
		e.summarySuppressedByScope = true
	}
	e.keywordFields.Summary = false
}

// settingFilter reports whether the explorer list filter currently owns key events.
func (e *graphExplorerState) settingFilter() bool {
	if e == nil {
		return false
	}
	return e.list.SettingFilter()
}

// searchRequest builds one legal explorer search request from the phrase input.
func (e *graphExplorerState) searchRequest(query string) (SearchRequest, error) {
	if e == nil {
		return SearchRequest{}, fmt.Errorf("explorer is not initialized")
	}
	query = strings.TrimSpace(query)
	if query == "" {
		return SearchRequest{}, fmt.Errorf("search phrase is empty")
	}
	graphRefs := e.effectiveSearchGraphRefs()
	if len(graphRefs) == 0 {
		return SearchRequest{}, fmt.Errorf("no graph is selected")
	}
	item, hasArtifact := e.effectiveSearchArtifact()
	if e.requiresArtifactSearchScope() && (!hasArtifact || strings.TrimSpace(item.ArtifactRef) == "") {
		return SearchRequest{}, fmt.Errorf("select or pin an artifact before using summary/vector search")
	}
	req := SearchRequest{
		GraphRefs:      graphRefs,
		Snapshot:       e.effectiveSearchSnapshot(),
		Query:          query,
		VisibilityMode: e.effectiveVisibilityMode(),
		TestMode:       e.effectiveTestMode(),
		InternalMode:   e.effectiveInternalMode(),
		IDSearchMode:   e.effectiveIDSearchMode(),
		Fields:         e.keywordFields.list(),
		Field:          strings.TrimSpace(e.vectorField),
		QueryText:      query,
		NodeType:       strings.TrimSpace(e.nodeType),
		Limit:          e.limit,
		SearchTypes:    e.searchMode.searchTypes(),
	}
	if hasArtifact {
		req.ArtifactRef = strings.TrimSpace(item.ArtifactRef)
		req.Branch = strings.TrimSpace(item.Branch)
	}
	return req, nil
}

// effectiveSearchSnapshot returns the active historical search pin when one exists.
func (e *graphExplorerState) effectiveSearchSnapshot() int64 {
	if e == nil {
		return 0
	}
	if e.structureContext != nil {
		if snapshot := e.structureContext.snapshotStart; snapshot > 0 {
			return snapshot
		}
	}
	if item, ok := e.selectedNode(); ok {
		if snapshot := item.snapshotStart; snapshot > 0 {
			return snapshot
		}
	}
	if root, ok := e.graphRootNode(); ok {
		if snapshot := root.snapshotStart; snapshot > 0 {
			return snapshot
		}
	}
	if e.lineageSnapshot > 0 {
		return e.lineageSnapshot
	}
	if item, ok := e.selectedArtifact(); ok {
		if item.CurrentSnapshot > 0 {
			return item.CurrentSnapshot
		}
	}
	return 0
}

// effectiveVisibilityMode returns the current visibility filter mode.
func (e *graphExplorerState) effectiveVisibilityMode() string {
	if e == nil {
		return graphExplorerSearchVisibilityModePublicOnly
	}
	if e.effectiveTestMode() == graphExplorerSearchTestModeIncludeTests {
		return graphExplorerSearchVisibilityModeIncludePrivate
	}
	switch strings.TrimSpace(e.visibilityMode) {
	case graphExplorerSearchVisibilityModeIncludePrivate:
		return graphExplorerSearchVisibilityModeIncludePrivate
	default:
		return graphExplorerSearchVisibilityModePublicOnly
	}
}

// effectiveTestMode returns the current test filter mode.
func (e *graphExplorerState) effectiveTestMode() string {
	if e == nil {
		return graphExplorerSearchTestModeHideTests
	}
	switch strings.TrimSpace(e.testMode) {
	case graphExplorerSearchTestModeIncludeTests:
		return graphExplorerSearchTestModeIncludeTests
	default:
		return graphExplorerSearchTestModeHideTests
	}
}

// effectiveInternalMode returns the current internal-package filter mode.
func (e *graphExplorerState) effectiveInternalMode() string {
	if e == nil {
		return graphExplorerSearchInternalModeIncludeInternal
	}
	switch strings.TrimSpace(e.internalMode) {
	case graphExplorerSearchInternalModeOnlyInternal:
		return graphExplorerSearchInternalModeOnlyInternal
	case graphExplorerSearchInternalModeExcludeInternal:
		return graphExplorerSearchInternalModeExcludeInternal
	default:
		return graphExplorerSearchInternalModeIncludeInternal
	}
}

// effectiveIDSearchMode returns the current ID search mode.
func (e *graphExplorerState) effectiveIDSearchMode() string {
	if e == nil {
		return graphExplorerSearchIDModeTailSymbol
	}
	switch strings.TrimSpace(e.idSearchMode) {
	case graphExplorerSearchIDModeExactFullID:
		return graphExplorerSearchIDModeExactFullID
	default:
		return graphExplorerSearchIDModeTailSymbol
	}
}

// SetSize applies layout constraints to the explorer list and detail panes.
func (e *graphExplorerState) SetSize(width int, height int) {
	if e == nil || width <= 0 || height <= 0 {
		return
	}
	prevListWidth := e.list.Width()
	prevListHeight := e.list.Height()
	prevDetailWidth := e.detail.Width
	prevDetailHeight := e.detail.Height
	e.width = width
	e.height = height
	bodyHeight := height - explorerHeaderLineCount
	if bodyHeight < 1 {
		bodyHeight = 1
	}
	listWidth := explorerListWidth(width)
	detailWidth := width - listWidth - 1
	if detailWidth < 24 {
		detailWidth = 24
	}
	frameWidth, frameHeight := chatPaneFrameSize()
	listInnerWidth := listWidth - frameWidth
	if listInnerWidth < 12 {
		listInnerWidth = 12
	}
	listInnerHeight := bodyHeight - frameHeight - e.listPaneHeaderLineCount()
	if listInnerHeight < 1 {
		listInnerHeight = 1
	}
	detailInnerWidth := detailWidth - frameWidth
	if detailInnerWidth < 16 {
		detailInnerWidth = 16
	}
	detailInnerHeight := bodyHeight - frameHeight
	if detailInnerHeight < 1 {
		detailInnerHeight = 1
	}
	e.list.SetSize(listInnerWidth, listInnerHeight)
	e.detail.Width = detailInnerWidth
	e.detail.Height = detailInnerHeight
	if prevListWidth != listInnerWidth || prevListHeight != listInnerHeight || prevDetailWidth != detailInnerWidth || prevDetailHeight != detailInnerHeight {
		e.refreshDetailViewport(false)
	}
}

// View renders the split explorer list and inspector panes.
func (e *graphExplorerState) View(listFocused bool, detailFocused bool) string {
	if e == nil {
		return ""
	}
	bodyHeight := max(1, e.height-explorerHeaderLineCount)
	width := max(1, e.width)
	listWidth := explorerListWidth(width)
	detailWidth := width - listWidth - 1
	if detailWidth < 24 {
		detailWidth = 24
	}
	listContent := strings.TrimRight(e.list.View(), "\n")
	if header := strings.TrimSpace(e.listPaneHeaderView()); header != "" {
		listContent = strings.TrimRight(strings.Join([]string{header, listContent}, "\n"), "\n")
	}
	listPanel := renderExplorerPane(listFocused, listWidth, bodyHeight, listContent)
	detailContent := e.detail.View()
	if strings.TrimSpace(detailContent) == "" {
		detailContent = "No explorer detail yet."
	}
	detailPanel := renderExplorerPane(detailFocused, detailWidth, bodyHeight, strings.TrimRight(detailContent, "\n"))
	body := lipgloss.NewStyle().
		Width(width).
		MaxWidth(width).
		Height(bodyHeight).
		MaxHeight(bodyHeight).
		Render(lipgloss.JoinHorizontal(lipgloss.Top, listPanel, " ", detailPanel))
	headerLines := []string{
		explorerHeaderLineStyle().Render(e.headerLine()),
		hintStyle().Render(e.subHeaderLine()),
	}
	header := lipgloss.NewStyle().
		Width(width).
		MaxWidth(width).
		Render(strings.Join(headerLines, "\n"))
	return lipgloss.NewStyle().
		Width(width).
		MaxWidth(width).
		Render(lipgloss.JoinVertical(lipgloss.Left, header, body))
}

func renderExplorerPane(focused bool, totalWidth int, totalHeight int, content string) string {
	totalWidth = max(1, totalWidth)
	totalHeight = max(1, totalHeight)
	frameWidth, frameHeight := chatPaneFrameSize()
	innerWidth := totalWidth - frameWidth
	if innerWidth < 1 {
		innerWidth = 1
	}
	innerHeight := totalHeight - frameHeight
	if innerHeight < 1 {
		innerHeight = 1
	}
	return paneFrameStyle(focused).
		Width(innerWidth).
		Height(innerHeight).
		Render(strings.TrimRight(content, "\n"))
}

// cycleSearchMode advances to the next search mode.
func (e *graphExplorerState) cycleSearchMode() {
	if e == nil {
		return
	}
	if _, ok := e.selectedSearchArtifact(); !ok {
		e.searchMode = graphExplorerSearchKeyword
		e.refreshDetailFromSelection()
		return
	}
	e.searchMode = e.searchMode.next()
	e.refreshDetailFromSelection()
}

// toggleKeywordField flips one keyword field selection.
func (e *graphExplorerState) toggleKeywordField(name string) {
	if e == nil {
		return
	}
	if strings.TrimSpace(name) == "summary" {
		if _, ok := e.selectedSearchArtifact(); !ok {
			e.keywordFields.Summary = false
			e.summarySuppressedByScope = true
			e.refreshDetailFromSelection()
			return
		}
		e.summarySuppressedByScope = false
	}
	e.keywordFields.toggle(name)
	e.refreshDetailFromSelection()
}

// cycleNodeType advances to the next node type filter.
func (e *graphExplorerState) cycleNodeType() {
	if e == nil {
		return
	}
	switch strings.TrimSpace(e.nodeType) {
	case "package":
		e.nodeType = "project"
	case "project":
		e.nodeType = "any"
	case "any":
		e.nodeType = "block"
	default:
		e.nodeType = "package"
	}
}

// cycleVisibilityMode advances the visibility search mode.
func (e *graphExplorerState) cycleVisibilityMode() {
	if e == nil {
		return
	}
	if e.visibilityMode == graphExplorerSearchVisibilityModeIncludePrivate {
		e.visibilityMode = graphExplorerSearchVisibilityModePublicOnly
		return
	}
	e.visibilityMode = graphExplorerSearchVisibilityModeIncludePrivate
}

// cycleTestMode advances the test search mode.
func (e *graphExplorerState) cycleTestMode() {
	if e == nil {
		return
	}
	if e.testMode == graphExplorerSearchTestModeIncludeTests {
		e.testMode = graphExplorerSearchTestModeHideTests
		return
	}
	e.testMode = graphExplorerSearchTestModeIncludeTests
}

// cycleInternalMode advances the internal-package search mode.
func (e *graphExplorerState) cycleInternalMode() {
	if e == nil {
		return
	}
	switch e.internalMode {
	case graphExplorerSearchInternalModeOnlyInternal:
		e.internalMode = graphExplorerSearchInternalModeExcludeInternal
	case graphExplorerSearchInternalModeExcludeInternal:
		e.internalMode = graphExplorerSearchInternalModeIncludeInternal
	default:
		e.internalMode = graphExplorerSearchInternalModeOnlyInternal
	}
}

// cycleIDSearchMode advances the ID search mode.
func (e *graphExplorerState) cycleIDSearchMode() {
	if e == nil {
		return
	}
	if e.idSearchMode == graphExplorerSearchIDModeExactFullID {
		e.idSearchMode = graphExplorerSearchIDModeTailSymbol
		return
	}
	e.idSearchMode = graphExplorerSearchIDModeExactFullID
}

// cycleVectorField advances to the next vector field.
func (e *graphExplorerState) cycleVectorField() {
	if e == nil {
		return
	}
	switch strings.TrimSpace(e.vectorField) {
	case "docstring":
		e.vectorField = "content"
	case "content":
		e.vectorField = "summary"
	default:
		e.vectorField = "docstring"
	}
}

// cycleRefsDirection advances to the next refs.find direction.
func (e *graphExplorerState) cycleRefsDirection() {
	if e == nil {
		return
	}
	if strings.TrimSpace(e.refsDirection) == "outbound" {
		e.refsDirection = "inbound"
		return
	}
	e.refsDirection = "outbound"
}

// cycleRefsScope advances to the next refs.find traversal scope.
func (e *graphExplorerState) cycleRefsScope() {
	if e == nil {
		return
	}
	switch strings.TrimSpace(e.refsScope) {
	case "source":
		e.refsScope = "global"
	case "global":
		e.refsScope = "artifact"
	default:
		e.refsScope = "source"
	}
}

// cycleNavEdge advances to the next graph.nav edge preset.
func (e *graphExplorerState) cycleNavEdge() {
	if e == nil {
		return
	}
	switch strings.TrimSpace(e.navEdge) {
	case "code.calls":
		e.navEdge = "code.contains"
	case "code.contains":
		e.navEdge = "code.depends_on"
	default:
		e.navEdge = "code.calls"
	}
}

// cycleNavDirection advances to the next graph.nav direction.
func (e *graphExplorerState) cycleNavDirection() {
	if e == nil {
		return
	}
	if strings.TrimSpace(e.navDirection) == "inbound" {
		e.navDirection = "outbound"
		return
	}
	e.navDirection = "inbound"
}

// cycleNavScope advances to the next graph.nav traversal scope.
func (e *graphExplorerState) cycleNavScope() {
	if e == nil {
		return
	}
	switch strings.TrimSpace(e.navScope) {
	case "source":
		e.navScope = "global"
	case "global":
		e.navScope = "artifact"
	default:
		e.navScope = "source"
	}
}

// cycleNavDepth advances to the next graph.nav recurse depth.
func (e *graphExplorerState) cycleNavDepth() {
	if e == nil {
		return
	}
	switch e.navDepth {
	case 1:
		e.navDepth = 2
	case 2:
		e.navDepth = 3
	default:
		e.navDepth = 1
	}
}

// toggleRaw flips the inspector raw-payload mode.
func (e *graphExplorerState) toggleRaw() {
	if e == nil {
		return
	}
	e.showRaw = !e.showRaw
	e.refreshDetailViewport(true)
}

// cycleLimit advances to the next explorer result limit.
func (e *graphExplorerState) cycleLimit() {
	if e == nil {
		return
	}
	switch e.limit {
	case 5:
		e.limit = 10
	case 10:
		e.limit = 20
	case 20:
		e.limit = 30
	default:
		e.limit = 5
	}
}

// cycleGraphScope advances to the next graph scope choice.
func (e *graphExplorerState) cycleGraphScope() {
	if e == nil || len(e.availableGraphs) == 0 {
		return
	}
	choices := append([]string{"all"}, e.availableGraphs...)
	current := strings.TrimSpace(defaultExplorerValue(e.activeGraphRef, "all"))
	index := 0
	for idx, choice := range choices {
		if choice == current {
			index = idx
			break
		}
	}
	index = (index + 1) % len(choices)
	if choices[index] == "all" {
		e.activeGraphRef = ""
		return
	}
	e.activeGraphRef = choices[index]
}

// graphScopeRefs returns the currently selected graph scope.
func (e *graphExplorerState) graphScopeRefs() []string {
	if e == nil {
		return nil
	}
	if graphRef := strings.TrimSpace(e.activeGraphRef); graphRef != "" {
		return []string{graphRef}
	}
	return append([]string{}, e.availableGraphs...)
}

// effectiveSearchGraphRefs returns the graph refs implied by the current explorer selection.
func (e *graphExplorerState) effectiveSearchGraphRefs() []string {
	if e == nil {
		return nil
	}
	if item, ok := e.effectiveSearchArtifact(); ok {
		if graphRef := strings.TrimSpace(item.GraphRef); graphRef != "" {
			return []string{graphRef}
		}
	}
	return e.graphScopeRefs()
}

// graphScopeLabel renders the compact graph scope label.
func (e *graphExplorerState) graphScopeLabel() string {
	if e == nil {
		return "<none>"
	}
	if graphRef := strings.TrimSpace(e.activeGraphRef); graphRef != "" {
		return graphRef
	}
	if len(e.availableGraphs) == 0 {
		return "<none>"
	}
	return "all"
}

// artifactPinLabel renders the compact pinned artifact label.
func (e *graphExplorerState) artifactPinLabel() string {
	if e == nil || !e.pinActive {
		return "<none>"
	}
	return strings.TrimSpace(explorerArtifactRefLabel(e.artifactPin.ArtifactRef, e.artifactPin.Branch))
}

// currentArtifactLabel renders the current artifact search scope, pinned or selected.
func (e *graphExplorerState) currentArtifactLabel() string {
	if e == nil {
		return "<none>"
	}
	if e.pinActive {
		return e.artifactPinLabel()
	}
	item, ok := e.selectedSearchArtifact()
	if !ok {
		return "<none>"
	}
	label := explorerArtifactRefLabel(item.ArtifactRef, item.Branch)
	return strings.TrimSpace(defaultExplorerValue(label, "<none>"))
}

// stepBackListMode restores the closest prior explorer dataset when possible.
func (e *graphExplorerState) stepBackListMode() bool {
	if e == nil {
		return false
	}
	if e.listMode == graphExplorerListStructure {
		return e.popStructureLevel()
	}
	switch e.listMode {
	case graphExplorerListNavigation:
		switch {
		case e.references != nil:
			e.listMode = graphExplorerListReferences
		case e.search != nil:
			e.listMode = graphExplorerListSearch
		default:
			e.listMode = graphExplorerListArtifacts
		}
	case graphExplorerListReferences:
		if e.search != nil {
			e.listMode = graphExplorerListSearch
		} else {
			e.listMode = graphExplorerListArtifacts
		}
	case graphExplorerListSearch:
		e.listMode = graphExplorerListArtifacts
	default:
		return false
	}
	e.rebuildList()
	e.refreshDetailFromSelection()
	return true
}

// clearArtifactPin removes the active explorer artifact scope.
func (e *graphExplorerState) clearArtifactPin() {
	if e == nil {
		return
	}
	e.pinActive = false
	e.artifactPin = ArtifactListItem{}
	e.applySearchScopeRules()
	e.refreshDetailFromSelection()
}

// pinArtifact activates one explorer artifact scope.
func (e *graphExplorerState) pinArtifact(item ArtifactListItem) {
	if e == nil {
		return
	}
	e.pinActive = true
	e.artifactPin = item
	e.applySearchScopeRules()
	e.refreshDetailFromSelection()
}

// setArtifacts stores artifact rows and switches the explorer list into artifact mode.
func (e *graphExplorerState) setArtifacts(response ArtifactListResponse) {
	if e == nil {
		return
	}
	e.clearGraphMode()
	e.lineageSnapshot = 0
	e.artifacts = append([]ArtifactListItem{}, response.Artifacts...)
	e.structureItems = nil
	e.structureRoot = ArtifactListItem{}
	e.structureLabel = ""
	e.structureContext = nil
	e.structureHistory = nil
	e.structureExitMode = graphExplorerListArtifacts
	e.listMode = graphExplorerListArtifacts
	e.rebuildList()
	e.restorePreferredSelection()
	e.refreshDetailFromSelection()
}

// setSearchResults stores search rows and switches the explorer list into search mode.
func (e *graphExplorerState) setSearchResults(response SearchResponse) {
	if e == nil {
		return
	}
	e.clearGraphMode()
	e.search = &response
	if response.Search.VisibilityMode != "" {
		e.visibilityMode = response.Search.VisibilityMode
	}
	if response.Search.TestMode != "" {
		e.testMode = response.Search.TestMode
	}
	if response.Search.InternalMode != "" {
		e.internalMode = response.Search.InternalMode
	}
	if response.Search.IDSearchMode != "" {
		e.idSearchMode = response.Search.IDSearchMode
	}
	e.searchResults = append([]SearchResult{}, response.Results...)
	e.references = nil
	e.referencesRoot = nil
	e.navigation = nil
	e.structureHistory = nil
	e.listMode = graphExplorerListSearch
	e.rebuildList()
	e.restorePreferredSelection()
	e.refreshDetailFromSelection()
}

// setReferences stores refs.find rows and switches the explorer list into references mode.
func (e *graphExplorerState) setReferences(response RefsFindResponse, context graphExplorerNodeItem) {
	if e == nil {
		return
	}
	e.clearGraphMode()
	e.references = &response
	e.referencesRoot = nil
	if response.Root != nil && strings.TrimSpace(response.Root.ID) != "" {
		root := graphExplorerNodeItem{
			graphRef:    strings.TrimSpace(response.GraphRef),
			id:          strings.TrimSpace(response.Root.ID),
			artifactRef: strings.TrimSpace(response.Root.ArtifactRef),
			branch:      strings.TrimSpace(response.Root.Branch),
			parentID:    strings.TrimSpace(response.Root.ParentID),
			filePath:    strings.TrimSpace(response.Root.FilePath),
			blockKind:   strings.TrimSpace(response.Root.BlockKind),
			nodeType:    explorerStructuralNodeType("", strings.TrimSpace(response.Root.BlockKind)),
		}
		e.referencesRoot = &root
	} else if strings.TrimSpace(context.id) != "" {
		contextCopy := context
		e.referencesRoot = &contextCopy
	}
	e.listMode = graphExplorerListReferences
	e.rebuildList()
	e.restorePreferredSelection()
	e.refreshDetailFromSelection()
}

// setNavigation stores graph.nav rows and switches the explorer list into navigation mode.
func (e *graphExplorerState) setNavigation(response GraphNavResponse) {
	if e == nil {
		return
	}
	e.navigation = &response
	e.listMode = graphExplorerListNavigation
	e.rebuildList()
	e.restorePreferredSelection()
	e.refreshDetailFromSelection()
}

// setOverview stores the latest artifact overview document for the inspector.
func (e *graphExplorerState) setOverview(response ArtifactOverviewResponse) {
	if e == nil {
		return
	}
	e.clearGraphMode()
	e.overview = &response
	e.lineageSnapshot = response.Snapshot
	e.structureRoot = ArtifactListItem{
		GraphRef:    strings.TrimSpace(response.GraphRef),
		ArtifactRef: strings.TrimSpace(response.ArtifactRef),
		Branch:      strings.TrimSpace(response.Branch),
	}
	e.structureLabel = explorerScopeDisplayLabel("", e.structureRoot.ArtifactRef, e.structureRoot.Branch)
	e.structureContext = nil
	e.structureItems = explorerOverviewStructureItems(response)
	if len(e.structureItems) > 0 {
		e.structureExitMode = graphExplorerListArtifacts
		e.structureHistory = nil
		e.listMode = graphExplorerListStructure
		e.rebuildList()
		e.restorePreferredSelection()
	}
	e.detailTitle = "Repository metadata"
	e.detailText = renderExplorerMetadataSummary(&response)
	e.detailRaw = prettyExplorerValue(explorerDataFirstMap(response.Response, "metadata"))
	e.refreshDetailViewport(true)
}

// setNodeFull stores the latest node expansion document for the inspector.
func (e *graphExplorerState) setNodeFull(response NodeFullResponse) {
	if e == nil {
		return
	}
	response.DetailMode = normalizeGraphExplorerNodeFullDetailMode(response.DetailMode)
	e.nodeFull = &response
	if e.nodeFullCache == nil {
		e.nodeFullCache = make(map[string]NodeFullResponse)
	}
	e.nodeFullCache[explorerNodeFullCacheKey(response.GraphRef, response.ArtifactRef, response.Branch, response.NodeID, response.DetailMode, response.Snapshot)] = response
	e.pendingNodeFullKey = ""
	e.detailTitle = "Node detail"
	e.detailText = renderExplorerNodeFullSummary(response)
	e.detailRaw = prettyExplorerJSON(response.Response)
	e.refreshDetailViewport(true)
}

// setStructureNavigation stores one structural browse response without switching into generic traversal mode.
func (e *graphExplorerState) setStructureNavigation(response GraphNavResponse, direction string, context graphExplorerNodeItem, preserveHistory bool) {
	if e == nil {
		return
	}
	e.clearGraphMode()
	e.navigation = &response
	if context.snapshotStart > 0 {
		e.lineageSnapshot = context.snapshotStart
	}
	nextRoot := e.structureRoot
	if root := explorerArtifactFromNode(context); strings.TrimSpace(root.ArtifactRef) != "" {
		nextRoot = root
	}
	items := explorerStructureItemsFromNav(response, strings.TrimSpace(context.id), explorerStructuralChildNodeType(context))
	if len(items) == 0 {
		if preserveHistory {
			e.structureRoot = nextRoot
			contextCopy := context
			e.structureContext = &contextCopy
			e.structureItems = nil
			e.listMode = graphExplorerListStructure
			e.rebuildList()
		}
		e.detailTitle = "Explorer detail"
		e.detailText = "## Structural browse\n\nNo structural child nodes were found for the selected item."
		e.detailRaw = prettyExplorerJSON(response.Response)
		e.refreshDetailViewport(true)
		return
	}
	if e.listMode != graphExplorerListStructure {
		e.structureExitMode = e.listMode
		e.structureHistory = nil
	} else if !preserveHistory {
		e.pushStructureLevel()
	}
	e.structureRoot = nextRoot
	if label := strings.TrimSpace(explorerScopeDisplayLabel(context.id, e.structureRoot.ArtifactRef, e.structureRoot.Branch)); label != "" {
		e.structureLabel = label
	}
	contextCopy := context
	e.structureContext = &contextCopy
	e.structureItems = items
	e.listMode = graphExplorerListStructure
	e.rebuildList()
	e.restorePreferredSelection()
	e.refreshDetailFromSelection()
}

// descendRepoRoot advances selection from the repo lineage row into the first project snapshot.
func (e *graphExplorerState) descendRepoRoot() bool {
	if e == nil || e.overview == nil {
		return false
	}
	item, ok := e.selectedNode()
	if !ok || !e.metadataRowSelected(item) {
		return false
	}
	items := explorerOverviewProjectSnapshotItems(*e.overview)
	if len(items) == 0 {
		e.detailTitle = "Repository metadata"
		e.detailText = renderExplorerMetadataSummary(e.overview)
		e.detailRaw = prettyExplorerValue(explorerDataFirstMap(e.overview.Response, "metadata"))
		e.refreshDetailViewport(true)
		return true
	}
	if e.listMode != graphExplorerListStructure {
		return false
	}
	for index, candidate := range e.structureItems {
		_ = index
		if e.metadataRowSelected(candidate) {
			continue
		}
		if e.restoreSelection(candidate.cacheKey()) {
			e.refreshDetailFromSelection()
			return true
		}
	}
	return false
}

// enterGraphNavigation promotes one graph.nav response into explicit graph-browse mode.
func (e *graphExplorerState) enterGraphNavigation(response GraphNavResponse, root graphExplorerNodeItem) {
	if e == nil {
		return
	}
	if !e.inGraphMode() {
		snapshot := e.currentListSnapshot()
		e.graphEntry = &snapshot
	}
	rootCopy := root
	e.graphRoot = &rootCopy
	e.setNavigation(response)
}

// stepBackGraphMode restores the pre-graph dataset.
func (e *graphExplorerState) stepBackGraphMode() bool {
	if e == nil || !e.inGraphMode() {
		return false
	}
	snapshot := *e.graphEntry
	e.clearGraphMode()
	return e.restoreListSnapshot(snapshot)
}

// pushStructureLevel snapshots the current structural frontier before descending to children.
func (e *graphExplorerState) pushStructureLevel() {
	if e == nil || e.listMode != graphExplorerListStructure || len(e.structureItems) == 0 {
		return
	}
	e.structureHistory = append(e.structureHistory, graphExplorerStructureLevel{
		items:        append([]graphExplorerNodeItem{}, e.structureItems...),
		root:         e.structureRoot,
		label:        e.structureLabel,
		selectionKey: e.currentSelectionKey(),
		context: func() *graphExplorerNodeItem {
			if e.structureContext == nil {
				return nil
			}
			copy := *e.structureContext
			return &copy
		}(),
	})
}

// popStructureLevel restores the previous structural frontier when history is available.
func (e *graphExplorerState) popStructureLevel() bool {
	if e == nil || len(e.structureHistory) == 0 {
		return false
	}
	level := e.structureHistory[len(e.structureHistory)-1]
	e.structureHistory = e.structureHistory[:len(e.structureHistory)-1]
	e.structureItems = append([]graphExplorerNodeItem{}, level.items...)
	e.structureRoot = level.root
	e.structureLabel = level.label
	e.structureContext = level.context
	e.listMode = graphExplorerListStructure
	e.rebuildList()
	e.restoreSelection(level.selectionKey)
	e.refreshDetailFromSelection()
	return true
}

// rebuildList regenerates the explorer list rows for the active list mode.
func (e *graphExplorerState) rebuildList() {
	if e == nil {
		return
	}
	currentSelectionKey := e.currentSelectionKey()
	var items []list.Item
	switch e.listMode {
	case graphExplorerListStructure:
		scope := strings.TrimSpace(e.structureContextLabelWithinWidth(max(12, e.list.Width()-8)))
		if scope == "" {
			e.list.Title = "Scope"
		} else {
			e.list.Title = "Scope " + scope
		}
		items = e.groupedStructureListItems()
	case graphExplorerListSearch:
		e.list.Title = "Results"
		for _, result := range e.searchResults {
			items = append(items, graphExplorerNodeItem{
				graphRef:        strings.TrimSpace(result.GraphRef),
				id:              strings.TrimSpace(result.ID),
				artifactRef:     strings.TrimSpace(result.ArtifactRef),
				branch:          strings.TrimSpace(result.Branch),
				parentID:        strings.TrimSpace(result.ParentID),
				filePath:        strings.TrimSpace(result.FilePath),
				blockKind:       strings.TrimSpace(result.BlockKind),
				tailSymbol:      strings.TrimSpace(result.TailSymbol),
				nodeType:        strings.TrimSpace(result.NodeType),
				visibility:      strings.TrimSpace(result.Visibility),
				internal:        result.Internal,
				isTest:          result.IsTest,
				summary:         strings.TrimSpace(result.Summary),
				docstring:       strings.TrimSpace(result.Docstring),
				label:           explorerNodeListLabel(strings.TrimSpace(result.ID), strings.TrimSpace(result.ArtifactRef), strings.TrimSpace(result.Branch)),
				sourceLabel:     renderExplorerSearchMetadataLabel(result.Metadata),
				descriptionMode: "search",
			})
		}
	case graphExplorerListReferences:
		e.list.Title = "References"
		if e.references != nil {
			for _, item := range e.references.Results {
				items = append(items, graphExplorerNodeItem{
					graphRef:    strings.TrimSpace(e.references.GraphRef),
					id:          strings.TrimSpace(item.ID),
					artifactRef: strings.TrimSpace(item.ArtifactRef),
					branch:      strings.TrimSpace(item.Branch),
					parentID:    strings.TrimSpace(item.ParentID),
					filePath:    strings.TrimSpace(item.FilePath),
					blockKind:   strings.TrimSpace(item.BlockKind),
					label:       explorerNodeListLabel(strings.TrimSpace(item.ID), strings.TrimSpace(item.ArtifactRef), strings.TrimSpace(item.Branch)),
					sourceLabel: "refs",
				})
			}
		}
	case graphExplorerListNavigation:
		e.list.Title = ""
		items = e.groupedNavigationListItems()
	default:
		e.list.Title = "Artifacts"
		for _, item := range e.artifacts {
			items = append(items, graphExplorerArtifactItem{artifact: item})
		}
	}
	e.list.SetItems(items)
	if e.width > 0 && e.height > 0 {
		e.SetSize(e.width, e.height)
	}
	if len(items) == 0 {
		e.list.ResetSelected()
		e.preferredSelectionKey = ""
		return
	}
	switch {
	case strings.TrimSpace(e.preferredSelectionKey) != "":
		if e.restorePreferredSelection() {
			break
		}
		if strings.TrimSpace(currentSelectionKey) != "" && e.restoreSelection(currentSelectionKey) {
			break
		}
		if len(items) > 0 {
			e.list.Select(0)
		}
	case strings.TrimSpace(currentSelectionKey) != "":
		e.restoreSelection(currentSelectionKey)
	case len(items) > 0 && e.list.Index() >= len(items):
		e.list.Select(len(items) - 1)
	case len(items) > 0 && e.list.Index() < 0:
		e.list.Select(0)
	}
	e.ensureSelectableSelection(1)
}

// refreshDetailFromSelection rebuilds the default inspector view from the current list selection.
func (e *graphExplorerState) refreshDetailFromSelection() {
	if e == nil {
		return
	}
	selectionKey := e.currentSelectionKey()
	oldTitle := e.detailTitle
	oldText := e.detailText
	oldRaw := e.detailRaw
	e.applySearchScopeRules()
	switch e.listMode {
	case graphExplorerListStructure:
		item, ok := e.list.SelectedItem().(graphExplorerNodeItem)
		if !ok {
			e.detailTitle = "Explorer"
			e.detailText = "## Explorer\n\nSelect one structural node to inspect its details."
			e.detailRaw = ""
			e.refreshDetailViewport(true)
			return
		}
		if e.metadataRowSelected(item) {
			e.detailTitle = "Repository metadata"
			e.detailText = renderExplorerMetadataSummary(e.overview)
			e.detailRaw = prettyExplorerValue(explorerDataFirstMap(e.overview.Response, "metadata"))
			break
		}
		if full, ok := e.cachedNodeFull(item); ok {
			e.detailTitle = "Node detail"
			e.detailText = renderExplorerNodeFullSummary(full)
			e.detailRaw = prettyExplorerJSON(full.Response)
			break
		}
		e.detailTitle = "Node detail"
		if e.pendingNodeFullKey == item.cacheKey() {
			e.detailText = renderExplorerNodePendingSummary(item, e.pinActive, e.artifactPinLabel())
		} else {
			e.detailText = renderExplorerNodeColdSummary(item, e.pinActive, e.artifactPinLabel())
		}
		e.detailRaw = prettyExplorerValue(explorerSelectedNodeRaw(item))
	case graphExplorerListSearch:
		item, ok := e.list.SelectedItem().(graphExplorerNodeItem)
		if !ok {
			e.detailTitle = "Search detail"
			e.detailText = "## Search detail\n\nRun a phrase search to inspect graph results here."
			e.detailRaw = ""
			e.refreshDetailViewport(true)
			return
		}
		if full, ok := e.cachedNodeFull(item); ok {
			e.detailTitle = "Node detail"
			e.detailText = renderExplorerNodeFullSummary(full)
			e.detailRaw = prettyExplorerJSON(full.Response)
			break
		}
		e.detailTitle = "Node detail"
		if e.pendingNodeFullKey == item.cacheKey() {
			e.detailText = renderExplorerNodePendingSummary(item, e.pinActive, e.artifactPinLabel())
		} else {
			e.detailText = renderExplorerNodeColdSummary(item, e.pinActive, e.artifactPinLabel())
		}
		e.detailRaw = prettyExplorerValue(explorerSelectedNodeRaw(item))
	case graphExplorerListReferences:
		item, ok := e.list.SelectedItem().(graphExplorerNodeItem)
		if !ok {
			e.detailTitle = "References"
			e.detailText = "## References\n\nRun a references query to inspect callers and reverse edges."
			e.detailRaw = ""
			e.refreshDetailViewport(true)
			return
		}
		if full, ok := e.cachedNodeFull(item); ok {
			e.detailTitle = "Node detail"
			e.detailText = renderExplorerNodeFullSummary(full)
			e.detailRaw = prettyExplorerJSON(full.Response)
			break
		}
		e.detailTitle = "Node detail"
		if e.pendingNodeFullKey == item.cacheKey() {
			e.detailText = renderExplorerNodePendingSummary(item, e.pinActive, e.artifactPinLabel())
		} else {
			e.detailText = renderExplorerNodeColdSummary(item, e.pinActive, e.artifactPinLabel())
		}
		e.detailRaw = prettyExplorerValue(explorerSelectedNodeRaw(item))
	case graphExplorerListNavigation:
		item, ok := e.list.SelectedItem().(graphExplorerNodeItem)
		if !ok {
			e.detailTitle = "Traversal"
			if e.navigation != nil {
				e.detailText = renderExplorerNavigationEmptyState(*e.navigation)
				e.detailRaw = prettyExplorerJSON(e.navigation.Response)
			} else {
				e.detailText = "## Traversal\n\nRun a traversal to inspect connected graph nodes."
				e.detailRaw = ""
			}
			e.refreshDetailViewport(true)
			return
		}
		if e.metadataRowSelected(item) {
			e.detailTitle = "Repository metadata"
			e.detailText = renderExplorerMetadataSummary(e.overview)
			e.detailRaw = prettyExplorerValue(explorerDataFirstMap(e.overview.Response, "metadata"))
			break
		}
		if full, ok := e.cachedNodeFull(item); ok {
			e.detailTitle = "Node detail"
			e.detailText = renderExplorerNodeFullSummary(full)
			e.detailRaw = prettyExplorerJSON(full.Response)
			break
		}
		e.detailTitle = "Node detail"
		if e.pendingNodeFullKey == item.cacheKey() {
			e.detailText = renderExplorerNodePendingSummary(item, e.pinActive, e.artifactPinLabel())
		} else {
			e.detailText = renderExplorerNodeColdSummary(item, e.pinActive, e.artifactPinLabel())
		}
		e.detailRaw = prettyExplorerValue(explorerSelectedNodeRaw(item))
	default:
		item, ok := e.list.SelectedItem().(graphExplorerArtifactItem)
		if !ok {
			e.detailTitle = "Artifacts"
			e.detailText = "## Artifacts\n\nBrowse artifacts, pin one, or search across the selected graph scope."
			e.detailRaw = ""
			e.refreshDetailViewport(true)
			return
		}
		e.detailTitle = "Artifact detail"
		e.detailText = renderExplorerArtifactSummary(item.artifact, e.pinActive, e.artifactPinLabel())
		e.detailRaw = ""
	}
	currentSelectionKey := e.currentSelectionKey()
	preservePreferredOffset := e.hasPreferredDetailOffset &&
		currentSelectionKey != "" &&
		currentSelectionKey == strings.TrimSpace(e.preferredDetailSelection)
	if !preservePreferredOffset {
		e.hasPreferredDetailOffset = false
		e.preferredDetailOffset = 0
		e.preferredDetailSelection = ""
	}
	resetTop := true
	if preservePreferredOffset {
		resetTop = false
	} else if selectionKey == currentSelectionKey && oldTitle == e.detailTitle && oldText == e.detailText && oldRaw == e.detailRaw {
		resetTop = false
	}
	e.refreshDetailViewport(resetTop)
}

// graphNavigationFrontier filters one graph navigation response down to frontier rows with the traversal root removed.
func graphNavigationFrontier(response GraphNavResponse) []GraphNavItem {
	frontier := make([]GraphNavItem, 0, len(response.Results))
	rootID := strings.TrimSpace(response.NodeID)
	for _, item := range response.Results {
		if strings.TrimSpace(item.ID) == rootID {
			continue
		}
		frontier = append(frontier, item)
	}
	return frontier
}

// navigationFrontier returns graph.nav results with the traversal root removed and active explorer filters applied.
func (e *graphExplorerState) navigationFrontier() []GraphNavItem {
	if e == nil || e.navigation == nil {
		return nil
	}
	filtered := make([]GraphNavItem, 0, len(e.navigation.Results))
	for _, item := range graphNavigationFrontier(*e.navigation) {
		if e.nodeItemVisible(e.navigationItemRow(item)) {
			filtered = append(filtered, item)
		}
	}
	return filtered
}

// refreshDetailViewport updates the rendered inspector viewport from the active detail buffers.
func (e *graphExplorerState) refreshDetailViewport(resetTop bool) {
	if e == nil {
		return
	}
	oldOffset := e.detail.YOffset
	if e.hasPreferredDetailOffset {
		oldOffset = e.preferredDetailOffset
	}
	body := strings.TrimSpace(e.detailText)
	if e.showRaw && strings.TrimSpace(e.detailRaw) != "" {
		body = "```json\n" + strings.TrimSpace(e.detailRaw) + "\n```"
	}
	if body == "" {
		body = "## Explorer\n\nNo explorer detail yet."
	}
	renderWidth := max(20, e.detail.Width-2)
	renderKey := fmt.Sprintf("%t|%d|%s", e.showRaw, renderWidth, body)
	content := e.detailRenderValue
	if renderKey != e.detailRenderKey {
		content = e.renderer.render(body, renderWidth)
		e.detailRenderKey = renderKey
		e.detailRenderValue = content
	}
	if strings.TrimSpace(content) == "" {
		content = body
	}
	setViewportContent(&e.detail, content, resetTop, false, oldOffset)
	e.hasPreferredDetailOffset = false
	e.preferredDetailOffset = 0
	e.preferredDetailSelection = ""
}

// cachedNodeFull returns one cached node.full payload for the selected node when available.
func (e *graphExplorerState) cachedNodeFull(item graphExplorerNodeItem) (NodeFullResponse, bool) {
	if e == nil || e.nodeFullCache == nil {
		return NodeFullResponse{}, false
	}
	mode := graphExplorerNodeFullDetailModeNormal
	if e.showRaw {
		mode = graphExplorerNodeFullDetailModeRaw
	}
	full, ok := e.nodeFullCache[explorerNodeFullCacheKey(item.graphRef, item.artifactRef, item.branch, item.id, mode, item.snapshotStart)]
	return full, ok
}

func (e *graphExplorerState) markPendingNodeFull(item graphExplorerNodeItem) {
	if e == nil {
		return
	}
	mode := graphExplorerNodeFullDetailModeNormal
	if e.showRaw {
		mode = graphExplorerNodeFullDetailModeRaw
	}
	e.pendingNodeFullKey = explorerNodeFullCacheKey(item.graphRef, item.artifactRef, item.branch, item.id, mode, item.snapshotStart)
}

// cachedNodeFullForStructuralDescend returns any cached node.full payload suitable for structural descend checks.
func (e *graphExplorerState) cachedNodeFullForStructuralDescend(item graphExplorerNodeItem) (NodeFullResponse, bool) {
	if e == nil || e.nodeFullCache == nil {
		return NodeFullResponse{}, false
	}
	for _, mode := range []string{graphExplorerNodeFullDetailModeNormal, graphExplorerNodeFullDetailModeRaw} {
		full, ok := e.nodeFullCache[explorerNodeFullCacheKey(item.graphRef, item.artifactRef, item.branch, item.id, mode, item.snapshotStart)]
		if ok {
			return full, true
		}
	}
	return NodeFullResponse{}, false
}

// explorerSelectedNodeRaw renders one compact raw payload for the currently selected node row.
func explorerSelectedNodeRaw(item graphExplorerNodeItem) map[string]any {
	return map[string]any{
		"graph_ref":    strings.TrimSpace(item.graphRef),
		"artifact_ref": strings.TrimSpace(item.artifactRef),
		"branch":       strings.TrimSpace(item.branch),
		"id":           strings.TrimSpace(item.id),
		"parent_id":    strings.TrimSpace(item.parentID),
		"file_path":    strings.TrimSpace(item.filePath),
		"block_kind":   strings.TrimSpace(item.blockKind),
		"tail_symbol":  strings.TrimSpace(item.tailSymbol),
		"node_type":    strings.TrimSpace(item.nodeType),
		"visibility":   strings.TrimSpace(item.visibility),
		"internal":     item.internal,
		"is_test":      item.isTest,
		"summary":      strings.TrimSpace(item.summary),
		"docstring":    strings.TrimSpace(item.docstring),
		"source_label": strings.TrimSpace(item.sourceLabel),
	}
}

// selectedArtifact returns the active artifact row when the explorer is browsing artifacts.
func (e *graphExplorerState) selectedArtifact() (ArtifactListItem, bool) {
	if e == nil {
		return ArtifactListItem{}, false
	}
	item, ok := e.list.SelectedItem().(graphExplorerArtifactItem)
	if !ok {
		return ArtifactListItem{}, false
	}
	return item.artifact, true
}

// selectedNode returns the active node row when the explorer is browsing node datasets.
func (e *graphExplorerState) selectedNode() (graphExplorerNodeItem, bool) {
	if e == nil {
		return graphExplorerNodeItem{}, false
	}
	item, ok := e.list.SelectedItem().(graphExplorerNodeItem)
	if !ok {
		return graphExplorerNodeItem{}, false
	}
	return item, true
}

// graphRootNode returns the anchored graph root while graph mode remains active.
func (e *graphExplorerState) graphRootNode() (graphExplorerNodeItem, bool) {
	if e == nil || e.graphRoot == nil {
		return graphExplorerNodeItem{}, false
	}
	return *e.graphRoot, true
}

// inGraphMode reports whether the explorer is currently browsing an explicit graph frontier.
func (e *graphExplorerState) inGraphMode() bool {
	return e != nil && e.graphEntry != nil
}

// clearGraphMode forgets the current graph-frontier return and history state.
func (e *graphExplorerState) clearGraphMode() {
	if e == nil {
		return
	}
	e.graphEntry = nil
	e.graphRoot = nil
	e.navigation = nil
}

// setPreferredSelectionKey remembers one row identity to restore after the next dataset rebuild.
func (e *graphExplorerState) setPreferredSelectionKey(selectionKey string) {
	if e == nil {
		return
	}
	e.preferredSelectionKey = strings.TrimSpace(selectionKey)
}

// setPreferredDetailOffset remembers one inspector scroll offset to restore after the next dataset rebuild.
func (e *graphExplorerState) setPreferredDetailOffset(offset int, selectionKey string) {
	if e == nil {
		return
	}
	if offset < 0 {
		offset = 0
	}
	e.preferredDetailOffset = offset
	e.preferredDetailSelection = strings.TrimSpace(selectionKey)
	e.hasPreferredDetailOffset = true
}

// restorePreferredSelection restores one queued row identity after the current rebuild.
func (e *graphExplorerState) restorePreferredSelection() bool {
	if e == nil || strings.TrimSpace(e.preferredSelectionKey) == "" {
		return false
	}
	if e.restoreSelection(e.preferredSelectionKey) {
		e.preferredSelectionKey = ""
		return true
	}
	return false
}

// currentSelectionKey returns the stable identity for the currently selected explorer row.
func (e *graphExplorerState) currentSelectionKey() string {
	if e == nil {
		return ""
	}
	if item, ok := e.selectedNode(); ok {
		return item.cacheKey()
	}
	if item, ok := e.selectedArtifact(); ok {
		return explorerArtifactSelectionKey(item)
	}
	return ""
}

// currentArtifactRef returns the artifact currently anchored by the active explorer dataset.
func (e *graphExplorerState) currentArtifactRef() string {
	if e == nil {
		return ""
	}
	withBranch := func(artifactRef string, branch string) string {
		artifactRef = strings.TrimSpace(artifactRef)
		branch = strings.TrimSpace(branch)
		if artifactRef == "" || strings.Contains(artifactRef, "@") || branch == "" {
			return artifactRef
		}
		return artifactRef + "@" + branch
	}
	switch e.listMode {
	case graphExplorerListArtifacts:
		if item, ok := e.selectedArtifact(); ok {
			return withBranch(item.ArtifactRef, item.Branch)
		}
	case graphExplorerListStructure:
		return withBranch(e.structureRoot.ArtifactRef, e.structureRoot.Branch)
	case graphExplorerListSearch:
		if item, ok := e.effectiveSearchArtifact(); ok {
			return withBranch(item.ArtifactRef, item.Branch)
		}
	case graphExplorerListReferences:
		if e.referencesRoot != nil {
			return withBranch(e.referencesRoot.artifactRef, e.referencesRoot.branch)
		}
	case graphExplorerListNavigation:
		if e.graphRoot != nil {
			return withBranch(e.graphRoot.artifactRef, e.graphRoot.branch)
		}
	}
	if item, ok := e.selectedNode(); ok {
		return withBranch(item.artifactRef, item.branch)
	}
	return ""
}

// metadataRowSelected reports whether the current list row is the synthetic repo metadata row.
func (e *graphExplorerState) metadataRowSelected(item graphExplorerNodeItem) bool {
	if e == nil {
		return false
	}
	switch strings.TrimSpace(item.nodeType) {
	case "metadata", explorerNodeTypeRepo:
		return true
	default:
		return false
	}
}

// currentListSnapshot captures the active dataset and selected row identity.
func (e *graphExplorerState) currentListSnapshot() graphExplorerListSnapshot {
	if e == nil {
		return graphExplorerListSnapshot{}
	}
	snapshot := graphExplorerListSnapshot{
		mode:              e.listMode,
		detailOffset:      e.detail.YOffset,
		structureRoot:     e.structureRoot,
		structureLabel:    e.structureLabel,
		structureExitMode: e.structureExitMode,
		lineageSnapshot:   e.lineageSnapshot,
	}
	if e.structureContext != nil {
		contextCopy := *e.structureContext
		snapshot.structureContext = &contextCopy
	}
	snapshot.structureItems = append([]graphExplorerNodeItem{}, e.structureItems...)
	if len(e.structureHistory) > 0 {
		snapshot.structureHistory = make([]graphExplorerStructureLevel, 0, len(e.structureHistory))
		for _, level := range e.structureHistory {
			levelCopy := graphExplorerStructureLevel{
				items:        append([]graphExplorerNodeItem{}, level.items...),
				root:         level.root,
				label:        level.label,
				selectionKey: level.selectionKey,
			}
			if level.context != nil {
				contextCopy := *level.context
				levelCopy.context = &contextCopy
			}
			snapshot.structureHistory = append(snapshot.structureHistory, levelCopy)
		}
	}
	if item, ok := e.selectedNode(); ok {
		snapshot.selectionKey = item.cacheKey()
		return snapshot
	}
	if item, ok := e.selectedArtifact(); ok {
		snapshot.selectionKey = explorerArtifactSelectionKey(item)
	}
	return snapshot
}

// restoreListSnapshot restores one prior dataset and selected-row identity.
func (e *graphExplorerState) restoreListSnapshot(snapshot graphExplorerListSnapshot) bool {
	if e == nil {
		return false
	}
	e.listMode = snapshot.mode
	e.structureRoot = snapshot.structureRoot
	e.structureLabel = snapshot.structureLabel
	e.structureItems = append([]graphExplorerNodeItem{}, snapshot.structureItems...)
	e.structureHistory = nil
	if len(snapshot.structureHistory) > 0 {
		e.structureHistory = make([]graphExplorerStructureLevel, 0, len(snapshot.structureHistory))
		for _, level := range snapshot.structureHistory {
			levelCopy := graphExplorerStructureLevel{
				items:        append([]graphExplorerNodeItem{}, level.items...),
				root:         level.root,
				label:        level.label,
				selectionKey: level.selectionKey,
			}
			if level.context != nil {
				contextCopy := *level.context
				levelCopy.context = &contextCopy
			}
			e.structureHistory = append(e.structureHistory, levelCopy)
		}
	}
	e.structureContext = nil
	if snapshot.structureContext != nil {
		contextCopy := *snapshot.structureContext
		e.structureContext = &contextCopy
	}
	e.structureExitMode = snapshot.structureExitMode
	e.lineageSnapshot = snapshot.lineageSnapshot
	e.rebuildList()
	e.restoreSelection(snapshot.selectionKey)
	e.setPreferredDetailOffset(snapshot.detailOffset, snapshot.selectionKey)
	e.refreshDetailFromSelection()
	return true
}

// restoreSelection aligns the list cursor with one cached node or artifact identity.
func (e *graphExplorerState) restoreSelection(selectionKey string) bool {
	if e == nil || strings.TrimSpace(selectionKey) == "" {
		return false
	}
	for index, item := range e.list.Items() {
		switch typed := item.(type) {
		case graphExplorerNodeItem:
			if typed.cacheKey() == selectionKey {
				e.list.Select(index)
				return true
			}
		case graphExplorerArtifactItem:
			if explorerArtifactSelectionKey(typed.artifact) == selectionKey {
				e.list.Select(index)
				return true
			}
		}
	}
	return false
}

// structureArtifactLabel renders the artifact label for the active structural browser scope.
func (e *graphExplorerState) structureArtifactLabel() string {
	if e == nil {
		return "<none>"
	}
	label := explorerHumanArtifactLabel(e.structureRoot.ArtifactRef, e.structureRoot.Branch)
	return defaultExplorerValue(strings.TrimSpace(label), "<none>")
}

// structureArtifactLabelWithinWidth renders the structural artifact label with left-side segment compaction.
func (e *graphExplorerState) structureArtifactLabelWithinWidth(width int) string {
	return explorerCompactSlashPath(e.structureArtifactLabel(), width)
}

// structureContextLabel renders the current structural browse location for header chrome.
func (e *graphExplorerState) structureContextLabel() string {
	if e == nil {
		return ""
	}
	if label := strings.TrimSpace(e.structureLabel); label != "" {
		return label
	}
	if item, ok := e.selectedNode(); ok {
		return defaultExplorerValue(item.Title(), "<node>")
	}
	return ""
}

// structureContextLabelWithinWidth renders the structural scope label with left-side segment compaction.
func (e *graphExplorerState) structureContextLabelWithinWidth(width int) string {
	return explorerCompactSlashPath(e.structureContextLabel(), width)
}

// explorerOverviewStructureItems converts overview project/package/block rows into the structural browser dataset.
func explorerOverviewStructureItems(response ArtifactOverviewResponse) []graphExplorerNodeItem {
	projectSnapshots := explorerOverviewProjectSnapshotItems(response)
	items := make([]graphExplorerNodeItem, 0, len(projectSnapshots)+1)
	if metadata := explorerDataFirstMap(response.Response, "metadata"); len(metadata) > 0 {
		items = append(items, graphExplorerNodeItem{
			graphRef:    strings.TrimSpace(response.GraphRef),
			id:          strings.TrimSpace(firstNonEmptyExplorerString(explorerAnyString(metadata["artifact_ref"]), response.ArtifactRef)),
			artifactRef: strings.TrimSpace(response.ArtifactRef),
			branch:      strings.TrimSpace(response.Branch),
			nodeType:    explorerNodeTypeRepo,
			label:       explorerHumanArtifactLabel(response.ArtifactRef, response.Branch),
		})
	}
	return append(items, projectSnapshots...)
}

// explorerOverviewProjectSnapshotItems converts overview project rows into one project snapshot frontier.
func explorerOverviewProjectSnapshotItems(response ArtifactOverviewResponse) []graphExplorerNodeItem {
	rows := explorerOverviewMetadataProjectSnapshots(response)
	if len(rows) == 0 {
		rows = explorerDataMaps(response.Response, "projects")
	}
	metadata := explorerDataFirstMap(response.Response, "metadata")
	descriptorLabels := explorerSnapshotDescriptorLabels(metadata["snapshot_descriptors"])
	nodeType := "project"
	if len(rows) == 0 {
		rows = explorerDataMaps(response.Response, "packages")
		nodeType = "package"
	}
	if len(rows) == 0 {
		rows = explorerDataMaps(response.Response, "blocks")
		nodeType = "block"
	}
	if nodeType != "project" {
		return explorerStructureItemsFromMaps(
			rows,
			strings.TrimSpace(response.GraphRef),
			strings.TrimSpace(response.ArtifactRef),
			strings.TrimSpace(response.Branch),
			nodeType,
		)
	}
	items := make([]graphExplorerNodeItem, 0, len(rows))
	for _, row := range rows {
		rowID := strings.TrimSpace(explorerAnyString(row["id"]))
		rowArtifactRef := firstNonEmptyExplorerString(strings.TrimSpace(explorerAnyString(row["artifact_ref"])), strings.TrimSpace(response.ArtifactRef))
		rowBranch := firstNonEmptyExplorerString(strings.TrimSpace(explorerAnyString(row["branch"])), strings.TrimSpace(response.Branch))
		if rowID == "" {
			continue
		}
		item := graphExplorerNodeItem{
			graphRef:         strings.TrimSpace(response.GraphRef),
			id:               rowID,
			artifactRef:      rowArtifactRef,
			branch:           rowBranch,
			blockKind:        strings.TrimSpace(explorerAnyString(row["block_kind"])),
			nodeType:         "project",
			tailSymbol:       strings.TrimSpace(explorerAnyString(row["tail_symbol"])),
			visibility:       strings.TrimSpace(explorerAnyString(row["visibility"])),
			internal:         explorerAnyBool(row["internal"]),
			isTest:           explorerAnyBool(row["is_test"]),
			snapshotStart:    explorerAnyInt(row["snapshot_start"]),
			snapshotEnd:      explorerAnyInt(row["snapshot_end"]),
			versionStart:     explorerAnyInt(row["version_start"]),
			versionSemverStr: strings.TrimSpace(explorerAnyString(row["version_semver_str"])),
			latestCommit:     strings.TrimSpace(explorerAnyString(row["latest_commit"])),
			summary:          strings.TrimSpace(explorerAnyString(row["summary"])),
			docstring:        strings.TrimSpace(explorerAnyString(row["docstring"])),
		}
		if label := strings.TrimSpace(descriptorLabels[item.snapshotStart]); label != "" {
			item.label = label
		} else {
			item.label = explorerProjectSnapshotLabel(item, item.snapshotStart)
		}
		items = append(items, item)
	}
	return items
}

// explorerStructureItemsFromNav converts graph.nav rows into structural browser rows.
func explorerStructureItemsFromNav(response GraphNavResponse, rootNodeID string, defaultNodeType string) []graphExplorerNodeItem {
	items := make([]graphExplorerNodeItem, 0, len(response.Results))
	for _, row := range response.Results {
		rowID := strings.TrimSpace(row.ID)
		if rowID == "" || rowID == strings.TrimSpace(rootNodeID) {
			continue
		}
		artifactRef := firstNonEmptyExplorerString(strings.TrimSpace(row.ArtifactRef), strings.TrimSpace(response.ArtifactRef))
		branch := firstNonEmptyExplorerString(strings.TrimSpace(row.Branch), strings.TrimSpace(response.Branch))
		item := graphExplorerNodeItem{
			graphRef:      strings.TrimSpace(response.GraphRef),
			id:            rowID,
			artifactRef:   artifactRef,
			branch:        branch,
			parentID:      strings.TrimSpace(row.ParentID),
			filePath:      strings.TrimSpace(row.FilePath),
			blockKind:     strings.TrimSpace(row.BlockKind),
			tailSymbol:    strings.TrimSpace(row.TailSymbol),
			nodeType:      explorerStructuralNodeType(defaultNodeType, strings.TrimSpace(row.BlockKind)),
			visibility:    strings.TrimSpace(row.Visibility),
			internal:      row.Internal,
			isTest:        row.IsTest,
			snapshotStart: response.Snapshot,
			label:         explorerScopeRowLabel(rowID, strings.TrimSpace(row.TailSymbol), artifactRef, branch),
		}
		items = append(items, item)
	}
	return items
}

// explorerStructureItemsFromMaps converts decoded overview rows into structural browser rows.
func explorerStructureItemsFromMaps(rows []map[string]any, graphRef string, artifactRef string, branch string, defaultNodeType string) []graphExplorerNodeItem {
	items := make([]graphExplorerNodeItem, 0, len(rows))
	for _, row := range rows {
		rowID := strings.TrimSpace(explorerAnyString(row["id"]))
		rowArtifactRef := firstNonEmptyExplorerString(strings.TrimSpace(explorerAnyString(row["artifact_ref"])), strings.TrimSpace(artifactRef))
		rowBranch := firstNonEmptyExplorerString(strings.TrimSpace(explorerAnyString(row["branch"])), strings.TrimSpace(branch))
		item := graphExplorerNodeItem{
			graphRef:         strings.TrimSpace(graphRef),
			id:               rowID,
			artifactRef:      rowArtifactRef,
			branch:           rowBranch,
			parentID:         strings.TrimSpace(explorerAnyString(row["parent_id"])),
			filePath:         strings.TrimSpace(explorerAnyString(row["file_path"])),
			blockKind:        strings.TrimSpace(explorerAnyString(row["block_kind"])),
			tailSymbol:       strings.TrimSpace(explorerAnyString(row["tail_symbol"])),
			nodeType:         explorerStructuralNodeType(defaultNodeType, explorerAnyString(row["block_kind"])),
			visibility:       strings.TrimSpace(explorerAnyString(row["visibility"])),
			internal:         explorerAnyBool(row["internal"]),
			isTest:           explorerAnyBool(row["is_test"]),
			snapshotStart:    explorerAnyInt(row["snapshot_start"]),
			snapshotEnd:      explorerAnyInt(row["snapshot_end"]),
			versionStart:     explorerAnyInt(row["version_start"]),
			versionSemverStr: strings.TrimSpace(explorerAnyString(row["version_semver_str"])),
			latestCommit:     strings.TrimSpace(explorerAnyString(row["latest_commit"])),
			summary:          strings.TrimSpace(explorerAnyString(row["summary"])),
			docstring:        strings.TrimSpace(explorerAnyString(row["docstring"])),
			label:            explorerScopeRowLabel(rowID, strings.TrimSpace(explorerAnyString(row["tail_symbol"])), rowArtifactRef, rowBranch),
		}
		if item.id == "" && item.filePath == "" {
			continue
		}
		items = append(items, item)
	}
	return items
}

// explorerScopeRowLabel renders one structural browser row label using only the final identifier segment.
func explorerScopeRowLabel(id string, tailSymbol string, artifactRef string, branch string) string {
	tailSymbol = strings.TrimSpace(explorerTrimNodeNamespace(tailSymbol))
	if tailSymbol != "" {
		return tailSymbol
	}
	label := explorerNodeListLabel(id, artifactRef, branch)
	label = strings.TrimSpace(strings.TrimPrefix(label, "…"))
	label = strings.Trim(strings.TrimSpace(label), "/")
	if slash := strings.LastIndex(label, "/"); slash >= 0 {
		label = strings.TrimSpace(label[slash+1:])
	}
	if label == "" {
		label = strings.TrimSpace(explorerTrimNodeNamespace(id))
	}
	return label
}

// explorerNodeListLabel renders one structural browser row label relative to its artifact root.
func explorerNodeListLabel(id string, artifactRef string, branch string) string {
	id = explorerTrimNodeNamespace(id)
	if id == "" {
		return ""
	}
	repoPath := explorerArtifactRepoPath(artifactRef, branch)
	label := id
	if repoPath != "" {
		label = strings.TrimPrefix(label, repoPath)
		label = strings.TrimPrefix(label, "/")
	}
	label = explorerTrimGitHubHost(label)
	label = strings.TrimSpace(label)
	if label == "" {
		label = explorerTrimGitHubHost(id)
	}
	if len(label) <= 44 {
		return label
	}
	return "…" + label[len(label)-43:]
}

// explorerNodeTailLabel renders the final identifier segment for compact header use.
func explorerNodeTailLabel(id string, artifactRef string, branch string) string {
	label := strings.TrimSpace(explorerNodeListLabel(id, artifactRef, branch))
	if label == "" {
		return ""
	}
	if index := strings.LastIndex(label, "/"); index >= 0 && index+1 < len(label) {
		return strings.TrimSpace(label[index+1:])
	}
	return label
}

// explorerScopeDisplayLabel renders the human explorer scope label without the GitHub host prefix.
func explorerScopeDisplayLabel(id string, artifactRef string, branch string) string {
	id = explorerTrimNodeNamespace(id)
	if id == "" {
		id = explorerArtifactRepoPath(artifactRef, branch)
	}
	return explorerTrimGitHubHost(id)
}

// explorerAnyBool extracts one boolean-ish value from decoded JSON fixtures.
func explorerAnyBool(value any) bool {
	switch typed := value.(type) {
	case bool:
		return typed
	case string:
		return strings.EqualFold(strings.TrimSpace(typed), "true")
	default:
		return strings.EqualFold(strings.TrimSpace(fmt.Sprint(typed)), "true")
	}
}

// graphExplorerStructureGroup describes one synthesized scope-browser group.
type graphExplorerStructureGroup struct {
	order int
	title string
	items []graphExplorerNodeItem
}

// groupedStructureListItems converts filtered structural rows into grouped list rows with counts.
func (e *graphExplorerState) groupedStructureListItems() []list.Item {
	return groupedNodeListItems(e.filteredStructureItems())
}

// groupedNavigationListItems converts filtered navigation rows into grouped list rows with counts.
func (e *graphExplorerState) groupedNavigationListItems() []list.Item {
	return groupedNodeListItems(e.filteredNavigationItems())
}

// groupedNodeListItems converts filtered node rows into grouped list rows with counts.
func groupedNodeListItems(filtered []graphExplorerNodeItem) []list.Item {
	if len(filtered) == 0 {
		return nil
	}
	groups := make(map[string]*graphExplorerStructureGroup)
	order := make([]string, 0, len(filtered))
	for _, item := range filtered {
		key, title, rank := explorerStructureGroupForItem(item)
		group, ok := groups[key]
		if !ok {
			group = &graphExplorerStructureGroup{order: rank, title: title}
			groups[key] = group
			order = append(order, key)
		}
		group.items = append(group.items, item)
	}
	sort.SliceStable(order, func(i, j int) bool {
		left := groups[order[i]]
		right := groups[order[j]]
		if left.order != right.order {
			return left.order < right.order
		}
		return strings.ToLower(left.title) < strings.ToLower(right.title)
	})
	items := make([]list.Item, 0, len(filtered)+len(order))
	for _, key := range order {
		group := groups[key]
		sort.SliceStable(group.items, func(i, j int) bool {
			return explorerStructureItemLess(group.items[i], group.items[j])
		})
		filterParts := make([]string, 0, len(group.items)+1)
		filterParts = append(filterParts, group.title)
		for _, row := range group.items {
			filterParts = append(filterParts, row.FilterValue())
		}
		items = append(items, graphExplorerGroupItem{
			title:       fmt.Sprintf("%s (%d)", group.title, len(group.items)),
			filterValue: strings.Join(filterParts, " "),
		})
		for _, row := range group.items {
			items = append(items, row)
		}
	}
	return items
}

// explorerStructureItemLess orders structural rows within one group.
func explorerStructureItemLess(left graphExplorerNodeItem, right graphExplorerNodeItem) bool {
	if strings.TrimSpace(left.nodeType) == "project" && strings.TrimSpace(right.nodeType) == "project" {
		if left.versionStart != right.versionStart {
			return left.versionStart > right.versionStart
		}
		if left.snapshotStart != right.snapshotStart {
			return left.snapshotStart > right.snapshotStart
		}
	}
	leftTitle := strings.ToLower(strings.TrimSpace(left.Title()))
	rightTitle := strings.ToLower(strings.TrimSpace(right.Title()))
	if leftTitle != rightTitle {
		return leftTitle < rightTitle
	}
	return strings.ToLower(strings.TrimSpace(left.id)) < strings.ToLower(strings.TrimSpace(right.id))
}

// filteredStructureItems applies the explorer visibility, internal, and test defaults to structure browsing.
func (e *graphExplorerState) filteredStructureItems() []graphExplorerNodeItem {
	if e == nil {
		return nil
	}
	filtered := make([]graphExplorerNodeItem, 0, len(e.structureItems))
	for _, item := range e.structureItems {
		if e.nodeItemVisible(item) {
			filtered = append(filtered, item)
		}
	}
	return filtered
}

// filteredNavigationItems applies the explorer visibility, internal, and test defaults to navigation rows.
func (e *graphExplorerState) filteredNavigationItems() []graphExplorerNodeItem {
	if e == nil || e.navigation == nil {
		return nil
	}
	filtered := make([]graphExplorerNodeItem, 0, len(e.navigation.Results))
	for _, item := range graphNavigationFrontier(*e.navigation) {
		row := e.navigationItemRow(item)
		if e.nodeItemVisible(row) {
			filtered = append(filtered, row)
		}
	}
	return filtered
}

// navigationItemRow converts one graph navigation result row into the shared explorer list shape.
func (e *graphExplorerState) navigationItemRow(item GraphNavItem) graphExplorerNodeItem {
	if e == nil || e.navigation == nil {
		return graphExplorerNodeItem{}
	}
	return graphExplorerNodeItem{
		graphRef:    strings.TrimSpace(e.navigation.GraphRef),
		id:          strings.TrimSpace(item.ID),
		artifactRef: strings.TrimSpace(item.ArtifactRef),
		branch:      strings.TrimSpace(item.Branch),
		parentID:    strings.TrimSpace(item.ParentID),
		filePath:    strings.TrimSpace(item.FilePath),
		blockKind:   strings.TrimSpace(item.BlockKind),
		tailSymbol:  strings.TrimSpace(item.TailSymbol),
		nodeType:    explorerStructuralNodeType("", strings.TrimSpace(item.BlockKind)),
		visibility:  strings.TrimSpace(item.Visibility),
		internal:    item.Internal,
		isTest:      item.IsTest,
		label:       explorerNodeTailLabel(strings.TrimSpace(item.ID), strings.TrimSpace(item.ArtifactRef), strings.TrimSpace(item.Branch)),
	}
}

// nodeItemVisible reports whether one structural or navigation row should render under the active explorer filters.
func (e *graphExplorerState) nodeItemVisible(item graphExplorerNodeItem) bool {
	if e == nil {
		return true
	}
	if e.effectiveTestMode() == graphExplorerSearchTestModeHideTests && item.isTest {
		return false
	}
	if !explorerStructureScopeExempt(item) {
		switch e.effectiveInternalMode() {
		case graphExplorerSearchInternalModeOnlyInternal:
			if !item.internal {
				return false
			}
		case graphExplorerSearchInternalModeExcludeInternal:
			if item.internal {
				return false
			}
		}
	}
	if explorerStructureVisibilityEligible(item) && e.effectiveVisibilityMode() == graphExplorerSearchVisibilityModePublicOnly && strings.EqualFold(strings.TrimSpace(item.visibility), "private") {
		return false
	}
	return true
}

// listPaneHeaderLineCount reports how many extra list-pane header lines the current mode needs.
func (e *graphExplorerState) listPaneHeaderLineCount() int {
	if e == nil {
		return 0
	}
	lines := e.listPaneHeaderLines()
	if len(lines) == 0 {
		return 0
	}
	return len(lines) + 1
}

// listPaneHeaderView renders a custom list-pane title/subtitle block when the current mode needs one.
func (e *graphExplorerState) listPaneHeaderView() string {
	if e == nil {
		return ""
	}
	lines := e.listPaneHeaderLines()
	if len(lines) == 0 {
		return ""
	}
	rendered := make([]string, 0, len(lines))
	for index, line := range lines {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		if index == 0 {
			rendered = append(rendered, selectedOptionStyle().Padding(0, 1).Render(line))
			continue
		}
		rendered = append(rendered, hintStyle().PaddingLeft(1).Render(line))
	}
	return strings.Join(rendered, "\n")
}

// listPaneHeaderLines returns the pane-local header lines for the active list mode.
func (e *graphExplorerState) listPaneHeaderLines() []string {
	if e == nil || e.listMode != graphExplorerListNavigation || e.navigation == nil {
		return nil
	}
	rootLabel := explorerNodeTailLabel(strings.TrimSpace(e.navigation.NodeID), strings.TrimSpace(e.navigation.ArtifactRef), strings.TrimSpace(e.navigation.Branch))
	title := graphNavigationPaneTitle(strings.TrimSpace(e.navigation.Direction), rootLabel)
	subtitle := graphNavigationPaneSubtitle(strings.TrimSpace(e.navigation.Direction), rootLabel)
	if e.list.Width() > 0 {
		title = truncateExplorerSnippet(title, max(16, e.list.Width()-4))
		subtitle = truncateExplorerSnippet(subtitle, max(16, e.list.Width()-4))
	}
	return []string{title, subtitle}
}

// explorerStructureScopeExempt reports whether one row should remain eligible regardless of internal-mode filtering.
func explorerStructureScopeExempt(item graphExplorerNodeItem) bool {
	switch strings.TrimSpace(item.nodeType) {
	case explorerNodeTypeRepo, "project":
		return true
	default:
		return false
	}
}

// explorerStructureVisibilityEligible reports whether one scope row meaningfully participates in public/private filtering.
func explorerStructureVisibilityEligible(item graphExplorerNodeItem) bool {
	switch strings.TrimSpace(item.nodeType) {
	case explorerNodeTypeRepo, "project", "package":
		return false
	default:
		return true
	}
}

// explorerStructureGroupForItem resolves the stable group key, label, and order for one structural row.
func explorerStructureGroupForItem(item graphExplorerNodeItem) (string, string, int) {
	nodeType := strings.TrimSpace(item.nodeType)
	blockKind := strings.TrimSpace(item.blockKind)
	switch nodeType {
	case explorerNodeTypeRepo:
		return "repo", "Repository", 0
	case "project":
		return "projects", "Projects", 10
	case "package":
		return "packages", "Packages", 20
	case "func", "function":
		return "functions", "Functions", 30
	case "method":
		return "methods", "Methods", 40
	}
	switch blockKind {
	case "struct":
		return "structs", "Structs", 50
	case "interface":
		return "interfaces", "Interfaces", 60
	case "type":
		return "types", "Types", 70
	case "type_alias":
		return "type_aliases", "Type Aliases", 80
	case "const":
		return "consts", "Consts", 90
	case "var":
		return "vars", "Vars", 100
	case "test":
		return "tests", "Tests", 110
	}
	if blockKind != "" {
		title := explorerStructureGroupTitle(blockKind)
		return blockKind, title, 200
	}
	if nodeType != "" {
		title := explorerStructureGroupTitle(nodeType)
		return nodeType, title, 210
	}
	return "other", "Other", 220
}

// explorerStructureGroupTitle converts one internal node/kind token into a compact title-cased group label.
func explorerStructureGroupTitle(value string) string {
	parts := strings.Fields(strings.ReplaceAll(strings.TrimSpace(value), "_", " "))
	for index, part := range parts {
		if part == "" {
			continue
		}
		parts[index] = strings.ToUpper(part[:1]) + strings.ToLower(part[1:])
	}
	return strings.Join(parts, " ")
}

// graphExplorerItemSelectable reports whether one list item can own explorer selection.
func graphExplorerItemSelectable(item list.Item) bool {
	_, ok := item.(graphExplorerGroupItem)
	return !ok
}

// ensureSelectableSelection nudges the current cursor onto the nearest selectable explorer row.
func (e *graphExplorerState) ensureSelectableSelection(direction int) bool {
	if e == nil {
		return false
	}
	items := e.list.Items()
	if len(items) == 0 {
		return false
	}
	index := graphExplorerSelectableIndex(items, e.list.Index(), direction)
	if index < 0 {
		return false
	}
	e.list.Select(index)
	return true
}

// graphExplorerSelectableIndex finds the nearest selectable list index from one starting point.
func graphExplorerSelectableIndex(items []list.Item, start int, direction int) int {
	if len(items) == 0 {
		return -1
	}
	if direction == 0 {
		direction = 1
	}
	if start < 0 {
		start = 0
	}
	if start >= len(items) {
		start = len(items) - 1
	}
	if graphExplorerItemSelectable(items[start]) {
		return start
	}
	for index := start; index >= 0 && index < len(items); index += direction {
		if graphExplorerItemSelectable(items[index]) {
			return index
		}
	}
	for index := start - direction; index >= 0 && index < len(items); index -= direction {
		if graphExplorerItemSelectable(items[index]) {
			return index
		}
	}
	return -1
}

// explorerCompactSlashPath removes leading slash segments first so scope labels preserve the meaningful tail.
func explorerCompactSlashPath(value string, width int) string {
	value = strings.TrimSpace(value)
	if value == "" || width <= 0 {
		return value
	}
	if len([]rune(value)) <= width {
		return value
	}
	segments := strings.Split(value, "/")
	for len(segments) > 1 {
		candidate := strings.Join(segments[1:], "/")
		if len([]rune(candidate)) <= width {
			return candidate
		}
		segments = segments[1:]
	}
	runes := []rune(value)
	if len(runes) <= width {
		return value
	}
	if width <= 1 {
		return string(runes[len(runes)-width:])
	}
	return "…" + string(runes[len(runes)-(width-1):])
}

// explorerArtifactRepoPath renders the branchless artifact repo path used for relative structural labels.
func explorerArtifactRepoPath(artifactRef string, branch string) string {
	artifactRef = strings.TrimSpace(artifactRef)
	branch = strings.TrimSpace(branch)
	if artifactRef == "" {
		return ""
	}
	if branch != "" {
		suffix := "@" + branch
		artifactRef = strings.TrimSuffix(artifactRef, suffix)
	}
	return strings.TrimSpace(artifactRef)
}

// explorerHumanArtifactLabel renders one artifact label without the GitHub host prefix.
func explorerHumanArtifactLabel(artifactRef string, branch string) string {
	label := explorerArtifactRefLabel(artifactRef, branch)
	return explorerTrimGitHubHost(label)
}

// explorerTrimGitHubHost removes the redundant GitHub host prefix from explorer labels.
func explorerTrimGitHubHost(value string) string {
	value = explorerTrimNodeNamespace(value)
	return strings.TrimPrefix(strings.TrimSpace(value), "github.com/")
}

// explorerTrimNodeNamespace removes synthetic explorer identity prefixes before display compaction.
func explorerTrimNodeNamespace(value string) string {
	value = strings.TrimSpace(value)
	for _, prefix := range []string{"project:", "package:", "repo:", "metadata:"} {
		value = strings.TrimPrefix(value, prefix)
	}
	return strings.TrimSpace(value)
}

// explorerStructuralNodeType prefers explicit structural types before falling back to block kind labels.
func explorerStructuralNodeType(nodeType string, blockKind string) string {
	switch strings.TrimSpace(nodeType) {
	case explorerNodeTypeRepo, "project", "package":
		return strings.TrimSpace(nodeType)
	}
	switch strings.TrimSpace(blockKind) {
	case "func":
		return "func"
	case "method":
		return "method"
	case "project", "package":
		return strings.TrimSpace(blockKind)
	case "":
		return defaultExplorerValue(strings.TrimSpace(nodeType), "block")
	default:
		return strings.TrimSpace(blockKind)
	}
}

// explorerStructuralChildNodeType infers the next structural child type from the current browse context.
func explorerStructuralChildNodeType(item graphExplorerNodeItem) string {
	switch strings.TrimSpace(item.nodeType) {
	case explorerNodeTypeRepo:
		return "project"
	case "project":
		return "package"
	case "package":
		return "block"
	case "struct", "interface", "type", "generic_type":
		return "method"
	default:
		switch strings.TrimSpace(item.blockKind) {
		case "struct", "interface", "type", "generic_type":
			return "method"
		default:
			return ""
		}
	}
}

// canDescendStructureNode reports whether one structural row should honor `]` descent in the current explorer state.
func (e *graphExplorerState) canDescendStructureNode(item graphExplorerNodeItem) bool {
	childType := explorerStructuralChildNodeType(item)
	if childType == "" {
		return false
	}
	if childType != "method" {
		return true
	}
	full, ok := e.cachedNodeFullForStructuralDescend(item)
	if !ok {
		return false
	}
	node := explorerDataFirstMap(full.Response, "node")
	if len(node) == 0 {
		return false
	}
	if len(explorerAnyStrings(node["contains_ids"])) > 0 {
		return true
	}
	return len(explorerAnyMaps(node["code.contains"])) > 0
}

// prettyExplorerJSON renders indented JSON for the inspector raw mode.
func prettyExplorerJSON(raw json.RawMessage) string {
	if len(raw) == 0 {
		return ""
	}
	var decoded any
	if err := json.Unmarshal(raw, &decoded); err != nil {
		return strings.TrimSpace(string(raw))
	}
	formatted, err := json.MarshalIndent(decoded, "", "  ")
	if err != nil {
		return strings.TrimSpace(string(raw))
	}
	return string(formatted)
}

// prettyExplorerValue renders one arbitrary Go value as indented JSON for the inspector raw mode.
func prettyExplorerValue(value any) string {
	if value == nil {
		return ""
	}
	raw, err := json.Marshal(value)
	if err != nil {
		return ""
	}
	return prettyExplorerJSON(raw)
}

// renderExplorerSearchMetadataLabel renders compact search ranking metadata for list rows.
func renderExplorerSearchMetadataLabel(metadata SearchResultMetadata) string {
	parts := make([]string, 0, 3)
	if metadata.Score > 0 {
		parts = append(parts, fmt.Sprintf("score %d", metadata.Score))
	}
	if metadata.TotalHits > 0 {
		parts = append(parts, fmt.Sprintf("hits %d", metadata.TotalHits))
	}
	if len(metadata.Sources) > 0 {
		sources := make([]string, 0, len(metadata.Sources))
		for source := range metadata.Sources {
			sources = append(sources, strings.TrimSpace(source))
		}
		sort.Strings(sources)
		if len(sources) > 0 {
			parts = append(parts, strings.Join(sources, "+"))
		}
	}
	return strings.Join(parts, "  •  ")
}

// renderExplorerArtifactSummary builds markdown inspector content for one artifact row.
func renderExplorerArtifactSummary(item ArtifactListItem, pinActive bool, pinLabel string) string {
	lines := []string{
		"## Artifact",
		"",
		explorerMarkdownBullet("Graph", defaultExplorerValue(item.GraphRef, "<none>")),
		explorerMarkdownBullet("Artifact", defaultExplorerValue(explorerHumanArtifactLabel(item.ArtifactRef, item.Branch), "<none>")),
		explorerMarkdownBullet("Branch", defaultExplorerValue(item.Branch, "<none>")),
		explorerMarkdownBullet("Snapshots", fmt.Sprintf("current=%d, ingest=%d", item.CurrentSnapshot, item.IngestSnapshot)),
		explorerMarkdownBullet("Latest tag", defaultExplorerValue(item.LatestTag, "<none>")),
		explorerMarkdownBullet("Latest release", defaultExplorerValue(item.LatestRelease, "<none>")),
		explorerMarkdownBullet("Enrichment mode", defaultExplorerValue(explorerEnrichmentModeLabel(item.EnrichmentMode), "<none>")),
		explorerMarkdownBullet("Enrichment status", defaultExplorerValue(item.EnrichmentStatus, "<none>")),
		explorerMarkdownBullet("Summary available", fmt.Sprintf("%t", item.SummaryAvailable)),
		explorerMarkdownBullet("Processed", defaultExplorerValue(item.ProcessedAt, "<none>")),
	}
	if pinActive {
		lines = append(lines, explorerMarkdownBullet("Pinned scope", defaultExplorerValue(pinLabel, "<none>")))
	}
	return strings.Join(lines, "\n")
}

// renderExplorerNodePendingSummary renders the temporary inspector state while node.full is loading.
func renderExplorerNodePendingSummary(item graphExplorerNodeItem, pinActive bool, pinLabel string) string {
	lines := []string{"## Node detail"}
	if summary := strings.TrimSpace(item.summary); summary != "" {
		lines = append(lines, "", "### Summary", "", summary)
	}
	if docstring := strings.TrimSpace(item.docstring); docstring != "" {
		lines = append(lines, "", "### Docstring", "", docstring)
	}
	lines = append(
		lines,
		"",
		"_Loading full node detail..._",
		"",
		explorerMarkdownBullet("Graph", defaultExplorerValue(item.graphRef, "<none>")),
		explorerMarkdownBullet("Artifact", defaultExplorerValue(explorerHumanArtifactLabel(item.artifactRef, item.branch), "<none>")),
		explorerMarkdownBullet("Branch", defaultExplorerValue(item.branch, "<none>")),
		explorerMarkdownBullet("Node ID", defaultExplorerValue(explorerTrimGitHubHost(item.id), "<none>")),
		explorerMarkdownBullet("Node type", defaultExplorerValue(item.nodeType, defaultExplorerValue(item.blockKind, "<none>"))),
		explorerMarkdownBullet("File", defaultExplorerValue(item.filePath, "<none>")),
	)
	if pinActive {
		lines = append(lines, "", explorerMarkdownBullet("Pinned scope", defaultExplorerValue(pinLabel, "<none>")))
	}
	return strings.Join(lines, "\n")
}

func renderExplorerNodeColdSummary(item graphExplorerNodeItem, pinActive bool, pinLabel string) string {
	lines := []string{"## Node detail"}
	if summary := strings.TrimSpace(item.summary); summary != "" {
		lines = append(lines, "", "### Summary", "", summary)
	}
	if docstring := strings.TrimSpace(item.docstring); docstring != "" {
		lines = append(lines, "", "### Docstring", "", docstring)
	}
	lines = append(
		lines,
		"",
		"_Node detail not loaded yet._",
		"",
		explorerMarkdownBullet("Graph", defaultExplorerValue(item.graphRef, "<none>")),
		explorerMarkdownBullet("Artifact", defaultExplorerValue(explorerHumanArtifactLabel(item.artifactRef, item.branch), "<none>")),
		explorerMarkdownBullet("Branch", defaultExplorerValue(item.branch, "<none>")),
		explorerMarkdownBullet("Node ID", defaultExplorerValue(explorerTrimGitHubHost(item.id), "<none>")),
		explorerMarkdownBullet("Node type", defaultExplorerValue(item.nodeType, defaultExplorerValue(item.blockKind, "<none>"))),
		explorerMarkdownBullet("File", defaultExplorerValue(item.filePath, "<none>")),
	)
	if pinActive {
		lines = append(lines, "", explorerMarkdownBullet("Pinned scope", defaultExplorerValue(pinLabel, "<none>")))
	}
	return strings.Join(lines, "\n")
}

// renderExplorerNavigationEmptyState builds markdown for an empty filtered graph frontier.
func renderExplorerNavigationEmptyState(response GraphNavResponse) string {
	title := graphNavigationLabel(strings.TrimSpace(response.Direction))
	lines := []string{
		"## " + title,
		"",
		fmt.Sprintf(
			"No %s `%s` neighbors were found for the selected root after filtering out the root node itself.",
			strings.ToLower(title),
			defaultExplorerValue(strings.TrimSpace(response.Edge), "code.depends_on"),
		),
		"",
		explorerMarkdownBullet("Graph", defaultExplorerValue(response.GraphRef, "<none>")),
		explorerMarkdownBullet("Artifact", defaultExplorerValue(explorerHumanArtifactLabel(response.ArtifactRef, response.Branch), "<none>")),
		explorerMarkdownBullet("Branch", defaultExplorerValue(response.Branch, "<none>")),
		explorerMarkdownBullet("Root node", defaultExplorerValue(explorerScopeDisplayLabel(response.NodeID, response.ArtifactRef, response.Branch), "<none>")),
		explorerMarkdownBullet("Traversal scope", defaultExplorerValue(response.TraversalScope, "artifact")),
		explorerMarkdownBullet("Depth", fmt.Sprintf("%d", response.Depth)),
		explorerMarkdownBullet("Limit", fmt.Sprintf("%d", response.Limit)),
	}
	return strings.Join(lines, "\n")
}

// renderExplorerMetadataSummary renders the artifact metadata row as a dedicated explorer detail view.
func renderExplorerMetadataSummary(response *ArtifactOverviewResponse) string {
	if response == nil {
		return "## Repository metadata\n\nNo repository metadata is loaded yet."
	}
	metadata := explorerDataFirstMap(response.Response, "metadata")
	if len(metadata) == 0 {
		return "## Repository metadata\n\nNo repository metadata is available for the selected artifact."
	}
	lines := []string{
		"## Repository metadata",
		"",
		explorerMarkdownBullet("Graph", defaultExplorerValue(response.GraphRef, "<none>")),
		explorerMarkdownBullet("Artifact", defaultExplorerValue(explorerHumanArtifactLabel(
			firstNonEmptyExplorerString(response.ArtifactRef, explorerAnyString(metadata["artifact_ref"])),
			firstNonEmptyExplorerString(response.Branch, explorerAnyString(metadata["branch"])),
		), "<none>")),
		explorerMarkdownBullet("Branch", defaultExplorerValue(firstNonEmptyExplorerString(response.Branch, explorerAnyString(metadata["branch"])), "<none>")),
	}
	rows := [][]string{
		{"current snapshot", explorerAnyString(metadata["current_snapshot"])},
		{"ingest snapshot", explorerAnyString(metadata["ingest_snapshot"])},
		{"latest tag", explorerAnyString(metadata["latest_tag"])},
		{"latest release", explorerAnyString(metadata["latest_release"])},
		{"module version", explorerAnyString(metadata["module_version"])},
		{"git describe", explorerAnyString(metadata["git_describe"])},
		{"target commit", explorerAnyString(metadata["target_commit"])},
		{"last processed commit", explorerAnyString(metadata["last_processed_commit"])},
		{"last structural commit", explorerAnyString(metadata["last_structural_commit"])},
		{"enrichment mode", explorerEnrichmentModeLabel(explorerAnyString(metadata["enrichment_mode"]))},
		{"enrichment status", explorerAnyString(metadata["enrichment_status"])},
		{"summary available", explorerAnyString(metadata["summary_available"])},
		{"processed at", explorerAnyString(metadata["processed_at"])},
	}
	lines = append(lines, "", "### Metadata", "", explorerMarkdownTable([]string{"Field", "Value"}, rows))
	if table := explorerNodeMetadataTableMarkdown(metadata); table != "" {
		lines = append(lines, "", "### All scalar fields", "", strings.TrimPrefix(table, "### Metadata\n\n"))
	}
	if costTable := explorerCostSummaryMarkdown(metadata["llm_cost_summary"]); costTable != "" {
		lines = append(lines, "", costTable)
	}
	projectSnapshots := explorerAnyMaps(metadata["project_snapshots"])
	if len(projectSnapshots) == 0 {
		projectSnapshots = explorerAnyMaps(metadata["repo_project_snapshots"])
	}
	if table := explorerMapTableMarkdown("Project snapshots", projectSnapshots); table != "" {
		lines = append(lines, "", table)
	}
	if table := explorerNodeAdditionalMetadataMarkdown(metadata); table != "" {
		lines = append(lines, "", table)
	}
	lines = append(lines, "", "_Raw metadata payload remains available in raw mode._")
	return strings.Join(lines, "\n")
}

// graphNavigationLabel renders the user-facing graph navigation title for one direction.
func graphNavigationLabel(direction string) string {
	switch strings.TrimSpace(direction) {
	case "inbound":
		return "Dependents"
	default:
		return "Dependencies"
	}
}

// graphNavigationContextLabel renders a root-aware navigation label for headers and list titles.
func graphNavigationContextLabel(direction string, rootLabel string) string {
	rootLabel = defaultExplorerValue(strings.TrimSpace(rootLabel), "<none>")
	switch strings.TrimSpace(direction) {
	case "inbound":
		return "Dependents of " + rootLabel
	default:
		return "Dependencies of " + rootLabel
	}
}

// graphNavigationPaneTitle renders the pane-local navigation title for one direction.
func graphNavigationPaneTitle(direction string, rootLabel string) string {
	rootLabel = defaultExplorerValue(strings.TrimSpace(rootLabel), "<none>")
	switch strings.TrimSpace(direction) {
	case "inbound":
		return rootLabel + " Dependents"
	default:
		return rootLabel + " Dependencies"
	}
}

// graphNavigationPaneSubtitle renders the muted pane-local navigation relationship hint.
func graphNavigationPaneSubtitle(direction string, rootLabel string) string {
	rootLabel = defaultExplorerValue(strings.TrimSpace(rootLabel), "<none>")
	switch strings.TrimSpace(direction) {
	case "inbound":
		return "Blocks that use " + rootLabel
	default:
		return "Blocks used by " + rootLabel
	}
}

// explorerCostSummaryMarkdown renders one compact cost summary table when cost metadata is available.
func explorerCostSummaryMarkdown(value any) string {
	summary, ok := value.(map[string]any)
	if !ok || len(summary) == 0 {
		return ""
	}
	latest, okLatest := summary["latest_run"].(map[string]any)
	lineage, okLineage := summary["lineage"].(map[string]any)
	if !okLatest && !okLineage {
		return ""
	}
	rows := make([][]string, 0, 2)
	if okLatest {
		rows = append(rows, explorerCostSummaryRow("latest run", latest))
	}
	if okLineage {
		rows = append(rows, explorerCostSummaryRow("lineage", lineage))
	}
	return strings.Join([]string{
		"### LLM cost",
		"",
		explorerMarkdownTable([]string{"Scope", "Provider calls", "Failures", "Duration", "Estimated USD", "Provider USD", "Updated"}, rows),
	}, "\n")
}

// explorerCostSummaryRow converts one decoded cost aggregate into one overview table row.
func explorerCostSummaryRow(scope string, totals map[string]any) []string {
	if len(totals) == 0 {
		return []string{scope, "", "", "", ""}
	}
	calls := []string{}
	if text := explorerCountLabel("summary", totals["summary_calls"]); text != "" {
		calls = append(calls, text)
	}
	if text := explorerCountLabel("embedding", totals["embedding_calls"]); text != "" {
		calls = append(calls, text)
	}
	costs, _ := totals["costs"].(map[string]any)
	return []string{
		scope,
		strings.Join(calls, ", "),
		explorerFailureSummaryLabel(totals),
		explorerDurationString(totals["duration_ms"]),
		explorerCurrencyString(costs["estimated_usd"]),
		explorerCurrencyString(costs["provider_reported_usd"]),
		explorerAnyString(totals["updated_at"]),
	}
}

// explorerCountLabel formats one named integer count for compact overview tables.
func explorerCountLabel(label string, value any) string {
	count := strings.TrimSpace(explorerAnyString(value))
	if count == "" || count == "0" {
		return ""
	}
	return fmt.Sprintf("%s %s", label, count)
}

// explorerFailureSummaryLabel formats one compact failure string for cost overview tables.
func explorerFailureSummaryLabel(totals map[string]any) string {
	parts := []string{}
	summaryFailures := strings.TrimSpace(explorerAnyString(totals["summary_failures"]))
	invalidPayloads := strings.TrimSpace(explorerAnyString(totals["invalid_summary_payloads"]))
	if summaryFailures != "" && summaryFailures != "0" {
		summaryText := fmt.Sprintf("summary total %s", summaryFailures)
		if invalidPayloads != "" && invalidPayloads != "0" {
			summaryText += fmt.Sprintf(" (invalid subset %s)", invalidPayloads)
		}
		parts = append(parts, summaryText)
	}
	if text := explorerCountLabel("embedding", totals["embedding_failures"]); text != "" {
		parts = append(parts, text)
	}
	if (summaryFailures == "" || summaryFailures == "0") && invalidPayloads != "" && invalidPayloads != "0" {
		parts = append(parts, fmt.Sprintf("invalid subset %s", invalidPayloads))
	}
	if len(parts) == 0 {
		return ""
	}
	return strings.Join(parts, ", ")
}

// explorerDurationString formats one millisecond duration field for the metadata table.
func explorerDurationString(value any) string {
	text := strings.TrimSpace(explorerAnyString(value))
	if text == "" || text == "0" {
		return ""
	}
	millis, err := strconv.ParseInt(text, 10, 64)
	if err != nil || millis <= 0 {
		return text
	}
	return (time.Duration(millis) * time.Millisecond).String()
}

// explorerCurrencyString formats one decoded numeric dollar field for display.
func explorerCurrencyString(value any) string {
	switch typed := value.(type) {
	case float64:
		return fmt.Sprintf("$%.4f", typed)
	case nil:
		return ""
	default:
		text := strings.TrimSpace(explorerAnyString(value))
		if text == "" {
			return ""
		}
		return "$" + text
	}
}

// explorerArtifactRefLabel renders one canonical artifact label without duplicating the branch suffix.
func explorerArtifactRefLabel(artifactRef string, branch string) string {
	artifactRef = strings.TrimSpace(artifactRef)
	if artifactRef != "" {
		return explorerTrimGitHubHost(artifactRef)
	}
	branch = strings.TrimSpace(branch)
	if branch == "" {
		return ""
	}
	return "@" + branch
}

// explorerEnrichmentModeLabel renders one compact user-facing enrichment mode label.
func explorerEnrichmentModeLabel(mode string) string {
	switch strings.TrimSpace(mode) {
	case "structural_only":
		return "none"
	case "embeddings_only":
		return "embeddings only"
	case "full_enrichment":
		return "full"
	default:
		return strings.TrimSpace(mode)
	}
}

// renderExplorerNodeFullSummary builds markdown inspector content for node.full responses.
func renderExplorerNodeFullSummary(response NodeFullResponse) string {
	node := explorerDataFirstMap(response.Response, "node")
	if len(node) == 0 {
		return strings.Join([]string{
			"## Node detail",
			"",
			explorerMarkdownBullet("Graph", defaultExplorerValue(response.GraphRef, "<none>")),
			explorerMarkdownBullet("Artifact", defaultExplorerValue(explorerHumanArtifactLabel(response.ArtifactRef, response.Branch), "<none>")),
			explorerMarkdownBullet("Branch", defaultExplorerValue(response.Branch, "<none>")),
			explorerMarkdownBullet("Node", defaultExplorerValue(explorerTrimGitHubHost(response.NodeID), "<none>")),
			"",
			"_Raw node payload remains available in raw mode._",
		}, "\n")
	}

	filePath := explorerAnyString(node["file_path"])
	blockKind := firstNonEmptyExplorerString(explorerAnyString(node["block_kind"]), explorerAnyString(node["code_unit_kind"]), explorerAnyString(node["node_domain"]))
	lines := []string{
		"## Node detail",
	}
	if summary := strings.TrimSpace(explorerAnyString(node["summary"])); summary != "" {
		lines = append(lines, "", "### Summary", "", summary)
	}
	if docstring := strings.TrimSpace(explorerAnyString(node["docstring"])); docstring != "" {
		lines = append(lines, "", "### Docstring", "", docstring)
	}
	if content := strings.TrimSpace(explorerAnyString(node["content"])); content != "" {
		lines = append(lines, "", "### Code", "", explorerMarkdownCodeFence(explorerCodeLanguage(filePath, blockKind), content))
	}
	lines = append(
		lines,
		"",
		explorerMarkdownBullet("Graph", defaultExplorerValue(response.GraphRef, "<none>")),
		explorerMarkdownBullet("Artifact", defaultExplorerValue(explorerHumanArtifactLabel(response.ArtifactRef, response.Branch), "<none>")),
		explorerMarkdownBullet("Branch", defaultExplorerValue(response.Branch, "<none>")),
		explorerMarkdownBullet("Node", defaultExplorerValue(explorerTrimGitHubHost(response.NodeID), "<none>")),
		explorerMarkdownBullet("Traversal scope", defaultExplorerValue(response.TraversalScope, "artifact")),
		explorerMarkdownBullet("File", defaultExplorerValue(filePath, "<none>")),
		explorerMarkdownBullet("Kind", defaultExplorerValue(blockKind, "<none>")),
	)
	if table := explorerMapTableMarkdown("Defines value of", explorerAnyMaps(node["defines_value_of"])); table != "" {
		lines = append(lines, "", table)
	}
	if table := explorerMapTableMarkdown("Callers", explorerAnyMaps(node["callers"])); table != "" {
		lines = append(lines, "", table)
	}
	if table := explorerMapTableMarkdown("Package callers", explorerAnyMaps(node["callers_pkg"])); table != "" {
		lines = append(lines, "", table)
	}
	if table := explorerMapTableMarkdown("Contains", explorerAnyMaps(node["contains"])); table != "" {
		lines = append(lines, "", table)
	}
	if table := explorerNodeAdditionalMetadataMarkdown(node); table != "" {
		lines = append(lines, "", table)
	}
	if table := explorerNodeMetadataTableMarkdown(node); table != "" {
		lines = append(lines, "", table)
	}
	if table := explorerNodeLLMCostMarkdown(response.Response); table != "" {
		lines = append(lines, "", table)
	}
	lines = append(lines, "", "_Raw node payload remains available in raw mode._")
	return strings.Join(lines, "\n")
}

// explorerNodeMetadataTableMarkdown renders all scalar node metadata fields not already promoted into dedicated sections.
func explorerNodeMetadataTableMarkdown(node map[string]any) string {
	if len(node) == 0 {
		return ""
	}
	skip := map[string]struct{}{
		"summary":          {},
		"docstring":        {},
		"content":          {},
		"callers":          {},
		"callers_pkg":      {},
		"contains":         {},
		"defines_value_of": {},
	}
	keys := make([]string, 0, len(node))
	for key, value := range node {
		if _, skipKey := skip[key]; skipKey {
			continue
		}
		switch value.(type) {
		case nil, []any, map[string]any:
			continue
		default:
			keys = append(keys, key)
		}
	}
	if len(keys) == 0 {
		return ""
	}
	sort.Strings(keys)
	rows := make([][]string, 0, len(keys))
	for _, key := range keys {
		rows = append(rows, []string{key, defaultExplorerValue(explorerAnyString(node[key]), "<none>")})
	}
	return strings.Join([]string{
		"### Metadata",
		"",
		explorerMarkdownTable([]string{"Field", "Value"}, rows),
	}, "\n")
}

// explorerNodeAdditionalMetadataMarkdown renders any remaining complex node metadata as compact JSON blocks.
func explorerNodeAdditionalMetadataMarkdown(node map[string]any) string {
	if len(node) == 0 {
		return ""
	}
	known := map[string]struct{}{
		"summary":          {},
		"docstring":        {},
		"content":          {},
		"callers":          {},
		"callers_pkg":      {},
		"contains":         {},
		"defines_value_of": {},
	}
	keys := make([]string, 0, len(node))
	for key, value := range node {
		if _, ok := known[key]; ok {
			continue
		}
		switch value.(type) {
		case []any, map[string]any:
			keys = append(keys, key)
		}
	}
	if len(keys) == 0 {
		return ""
	}
	sort.Strings(keys)
	sections := make([]string, 0, len(keys))
	for _, key := range keys {
		payload, err := json.MarshalIndent(node[key], "", "  ")
		if err != nil {
			continue
		}
		sections = append(sections, "### "+strings.ReplaceAll(key, "_", " "))
		sections = append(sections, "")
		sections = append(sections, explorerMarkdownCodeFence("json", string(payload)))
	}
	return strings.Join(sections, "\n")
}

// explorerMarkdownBullet renders one label/value bullet for markdown detail panes.
func explorerMarkdownBullet(label string, value string) string {
	return fmt.Sprintf("- **%s:** %s", strings.TrimSpace(label), strings.TrimSpace(value))
}

// explorerMarkdownTable renders a compact markdown table.
func explorerMarkdownTable(headers []string, rows [][]string) string {
	if len(headers) == 0 {
		return ""
	}
	lines := []string{
		"| " + strings.Join(headers, " | ") + " |",
		"| " + strings.Join(explorerMarkdownRuleRow(len(headers)), " | ") + " |",
	}
	for _, row := range rows {
		cells := make([]string, 0, len(headers))
		for idx := range headers {
			value := ""
			if idx < len(row) {
				value = explorerMarkdownCell(row[idx])
			}
			cells = append(cells, value)
		}
		lines = append(lines, "| "+strings.Join(cells, " | ")+" |")
	}
	return strings.Join(lines, "\n")
}

// explorerMarkdownRuleRow builds the separator row for a markdown table.
func explorerMarkdownRuleRow(columns int) []string {
	row := make([]string, 0, columns)
	for i := 0; i < columns; i++ {
		row = append(row, "---")
	}
	return row
}

// explorerMarkdownCell normalizes markdown table cell content.
func explorerMarkdownCell(value string) string {
	value = strings.TrimSpace(value)
	if value == "" {
		return "-"
	}
	value = strings.ReplaceAll(value, "|", "/")
	value = strings.ReplaceAll(value, "\n", " ")
	return truncateExplorerSnippet(value, 72)
}

// explorerMapTableMarkdown renders one node relation table section from raw node.full edges.
func explorerMapTableMarkdown(title string, rows []map[string]any) string {
	if len(rows) == 0 {
		return ""
	}
	tableRows := make([][]string, 0, min(len(rows), 8))
	for idx, row := range rows {
		if idx >= 8 {
			break
		}
		tableRows = append(tableRows, []string{
			firstNonEmptyExplorerString(explorerAnyString(row["file_path"]), explorerTrimGitHubHost(explorerAnyString(row["id"]))),
			firstNonEmptyExplorerString(explorerAnyString(row["block_kind"]), explorerAnyString(row["parent_id"]), "<node>"),
			explorerHumanArtifactLabel(explorerAnyString(row["artifact_ref"]), explorerAnyString(row["branch"])),
		})
	}
	return strings.Join([]string{
		"### " + strings.TrimSpace(title),
		"",
		explorerMarkdownTable([]string{"Node", "Kind", "Artifact"}, tableRows),
	}, "\n")
}

// explorerNodeLLMCostMarkdown renders one compact node-attributed LLM cost section from node.full payloads.
func explorerNodeLLMCostMarkdown(raw json.RawMessage) string {
	rows := explorerDataMaps(raw, "llm_calls")
	if len(rows) == 0 {
		return ""
	}
	var estimated float64
	var provider float64
	summaryCalls := 0
	embeddingCalls := 0
	for _, row := range rows {
		switch strings.TrimSpace(explorerAnyString(row["llm_operation"])) {
		case "summary":
			summaryCalls++
		case "embedding":
			embeddingCalls++
		}
		estimated += explorerAnyFloat(row["estimated_cost_usd"])
		provider += explorerAnyFloat(row["provider_reported_cost_usd"])
	}
	callLabels := make([]string, 0, 2)
	if label := explorerCountLabel("summary", summaryCalls); label != "" {
		callLabels = append(callLabels, label)
	}
	if label := explorerCountLabel("embedding", embeddingCalls); label != "" {
		callLabels = append(callLabels, label)
	}
	return strings.Join([]string{
		"### Lineage node LLM cost",
		"",
		"_Aggregate LLM cost for this node id across the current artifact lineage._",
		"",
		explorerMarkdownTable([]string{"Calls", "Estimated", "Provider"}, [][]string{{
			strings.TrimSpace(strings.Join(callLabels, ", ")),
			explorerCurrencyString(estimated),
			explorerCurrencyString(provider),
		}}),
	}, "\n")
}

// explorerDataMaps returns one slice of object rows from a raw DQL payload.
func explorerDataMaps(raw json.RawMessage, key string) []map[string]any {
	data := explorerPayloadData(raw)
	if len(data) == 0 {
		return nil
	}
	return explorerAnyMaps(data[key])
}

// explorerDataFirstMap returns the first object row for one key from a raw DQL payload.
func explorerDataFirstMap(raw json.RawMessage, key string) map[string]any {
	rows := explorerDataMaps(raw, key)
	if len(rows) == 0 {
		return nil
	}
	return rows[0]
}

// explorerPayloadData unwraps the common top-level or nested data object from raw DQL JSON.
func explorerPayloadData(raw json.RawMessage) map[string]any {
	if len(raw) == 0 {
		return nil
	}
	var payload map[string]any
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil
	}
	if nested, ok := payload["data"].(map[string]any); ok {
		return nested
	}
	return payload
}

// explorerAnyMaps converts one arbitrary JSON array into a slice of objects.
func explorerAnyMaps(value any) []map[string]any {
	items, ok := value.([]any)
	if !ok {
		return nil
	}
	rows := make([]map[string]any, 0, len(items))
	for _, item := range items {
		row, ok := item.(map[string]any)
		if !ok {
			continue
		}
		rows = append(rows, row)
	}
	return rows
}

// explorerAnyStrings converts one arbitrary JSON array into a slice of strings.
func explorerAnyStrings(value any) []string {
	switch typed := value.(type) {
	case []string:
		return append([]string(nil), typed...)
	case []any:
		values := make([]string, 0, len(typed))
		for _, item := range typed {
			text := strings.TrimSpace(explorerAnyString(item))
			if text == "" {
				continue
			}
			values = append(values, text)
		}
		return values
	default:
		return nil
	}
}

// explorerAnyString converts one arbitrary decoded JSON value into display text.
func explorerAnyString(value any) string {
	switch typed := value.(type) {
	case string:
		return strings.TrimSpace(typed)
	case []any:
		parts := make([]string, 0, len(typed))
		for _, item := range typed {
			if text := strings.TrimSpace(explorerAnyString(item)); text != "" {
				parts = append(parts, text)
			}
		}
		return strings.Join(parts, ", ")
	case bool:
		return fmt.Sprintf("%t", typed)
	case float64:
		if typed == float64(int64(typed)) {
			return fmt.Sprintf("%d", int64(typed))
		}
		return fmt.Sprintf("%.2f", typed)
	default:
		if typed == nil {
			return ""
		}
		return strings.TrimSpace(fmt.Sprintf("%v", typed))
	}
}

// explorerAnyFloat converts one arbitrary decoded JSON number into float64.
func explorerAnyFloat(value any) float64 {
	switch typed := value.(type) {
	case float64:
		return typed
	case int:
		return float64(typed)
	case int64:
		return float64(typed)
	case json.Number:
		parsed, _ := typed.Float64()
		return parsed
	default:
		return 0
	}
}

// explorerAnyInt converts one arbitrary decoded JSON number into int64.
func explorerAnyInt(value any) int64 {
	switch typed := value.(type) {
	case int:
		return int64(typed)
	case int64:
		return typed
	case float64:
		return int64(typed)
	case json.Number:
		parsed, _ := typed.Int64()
		return parsed
	default:
		return 0
	}
}

// explorerOverviewMetadataProjectSnapshots extracts project snapshot rows nested under repo metadata.
func explorerOverviewMetadataProjectSnapshots(response ArtifactOverviewResponse) []map[string]any {
	metadata := explorerDataFirstMap(response.Response, "metadata")
	if len(metadata) == 0 {
		return nil
	}
	if rows := explorerAnyMaps(metadata["project_snapshots"]); len(rows) > 0 {
		return rows
	}
	return explorerAnyMaps(metadata["repo_project_snapshots"])
}

// explorerSnapshotDescriptorLabels maps one snapshot/version number to the richest available display label.
func explorerSnapshotDescriptorLabels(raw any) map[int64]string {
	rows := make(map[int64]string)
	encoded := strings.TrimSpace(explorerAnyString(raw))
	if encoded == "" {
		return rows
	}
	var descriptors []struct {
		SnapshotInt      int64  `json:"snapshot_int"`
		VersionInt       int64  `json:"version_int"`
		VersionSemverStr string `json:"version_semver_str"`
		LatestTag        string `json:"latest_tag"`
		LatestRelease    string `json:"latest_release"`
		ModuleVersion    string `json:"module_version"`
		GitDescribe      string `json:"git_describe"`
		Commit           string `json:"commit"`
	}
	if err := json.Unmarshal([]byte(encoded), &descriptors); err != nil {
		return rows
	}
	for _, descriptor := range descriptors {
		snapshot := descriptor.SnapshotInt
		if snapshot <= 0 {
			continue
		}
		label := firstNonEmptyExplorerString(
			strings.TrimSpace(descriptor.VersionSemverStr),
			strings.TrimSpace(descriptor.LatestTag),
			strings.TrimSpace(descriptor.LatestRelease),
			strings.TrimSpace(descriptor.ModuleVersion),
			strings.TrimSpace(descriptor.GitDescribe),
			explorerShortCommit(strings.TrimSpace(descriptor.Commit)),
		)
		label = explorerMeaningfulSnapshotDescriptorLabel(label)
		if label == "" {
			continue
		}
		rows[snapshot] = label
	}
	return rows
}

// explorerMeaningfulSnapshotDescriptorLabel removes low-information descriptor labels.
func explorerMeaningfulSnapshotDescriptorLabel(label string) string {
	label = strings.TrimSpace(label)
	switch label {
	case "", "0":
		return ""
	default:
		return label
	}
}

// explorerProjectSnapshotLabel renders one fallback label for a project snapshot row.
func explorerProjectSnapshotLabel(item graphExplorerNodeItem, snapshotStart int64) string {
	if label := strings.TrimSpace(item.versionSemverStr); label != "" {
		return label
	}
	if snapshotStart > 0 {
		return fmt.Sprintf("snapshot %d", snapshotStart)
	}
	if short := explorerShortCommit(item.latestCommit); short != "" {
		return short
	}
	if label := explorerNodeListLabel(item.id, item.artifactRef, item.branch); label != "" {
		return label
	}
	return "project"
}

// explorerShortCommit returns a compact git hash label for one commit.
func explorerShortCommit(commit string) string {
	commit = strings.TrimSpace(commit)
	if len(commit) > 12 {
		return commit[:12]
	}
	return commit
}

// firstNonEmptyExplorerString returns the first non-empty string from the provided values.
func firstNonEmptyExplorerString(values ...string) string {
	for _, value := range values {
		if strings.TrimSpace(value) != "" {
			return strings.TrimSpace(value)
		}
	}
	return ""
}

// explorerMarkdownCodeFence renders a fenced markdown code block for Glamour.
func explorerMarkdownCodeFence(language string, code string) string {
	language = strings.TrimSpace(language)
	code = strings.TrimSpace(code)
	if code == "" {
		return ""
	}
	if language == "" {
		return "```\n" + code + "\n```"
	}
	return "```" + language + "\n" + code + "\n```"
}

// explorerCodeLanguage infers a fence language from file path or block kind.
func explorerCodeLanguage(filePath string, blockKind string) string {
	switch strings.TrimPrefix(strings.ToLower(filepath.Ext(strings.TrimSpace(filePath))), ".") {
	case "go", "md", "markdown", "js", "ts", "tsx", "jsx", "json", "yaml", "yml", "toml", "sh", "bash", "py", "rb", "java", "kt", "rs", "c", "h", "cpp", "hpp", "sql":
		return strings.TrimPrefix(strings.ToLower(filepath.Ext(strings.TrimSpace(filePath))), ".")
	}
	switch strings.TrimSpace(strings.ToLower(blockKind)) {
	case "markdown":
		return "md"
	case "json":
		return "json"
	case "yaml":
		return "yaml"
	case "toml":
		return "toml"
	case "sql":
		return "sql"
	default:
		return ""
	}
}

// explorerHeaderLineStyle returns the shared header-chip style for explorer status rows.
func explorerHeaderLineStyle() lipgloss.Style {
	return selectedOptionStyle().Padding(0, 1)
}

// explorerListWidth returns the outer width allocated to the explorer list pane.
func explorerListWidth(total int) int {
	width := total / 3
	if width < 28 {
		width = 28
	}
	if width > 44 {
		width = 44
	}
	if width >= total {
		return total
	}
	return width
}

// truncateExplorerSnippet shortens long snippets for compact explorer rendering.
func truncateExplorerSnippet(value string, limit int) string {
	value = strings.Join(strings.Fields(strings.TrimSpace(value)), " ")
	if limit <= 0 {
		limit = 84
	}
	runes := []rune(value)
	if len(runes) <= limit {
		return value
	}
	if limit <= 3 {
		return string(runes[:limit])
	}
	return string(runes[:limit-3]) + "..."
}

// defaultExplorerValue returns fallback when the input value is blank.
func defaultExplorerValue(value string, fallback string) string {
	value = strings.TrimSpace(value)
	if value == "" {
		return fallback
	}
	return value
}

// dedupeExplorerStrings removes blank and duplicate strings while preserving order.
func dedupeExplorerStrings(values []string) []string {
	if len(values) == 0 {
		return nil
	}
	seen := make(map[string]struct{}, len(values))
	deduped := make([]string, 0, len(values))
	for _, value := range values {
		value = strings.TrimSpace(value)
		if value == "" {
			continue
		}
		if _, ok := seen[value]; ok {
			continue
		}
		seen[value] = struct{}{}
		deduped = append(deduped, value)
	}
	return deduped
}
