// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"encoding/json"
	"fmt"
	"sort"
	"strings"

	"github.com/charmbracelet/bubbles/list"
	"github.com/charmbracelet/bubbles/viewport"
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
)

// graphExplorerListMode identifies which dataset is currently rendered in the explorer list pane.
type graphExplorerListMode string

const (
	// graphExplorerListArtifacts renders browsable artifact rows.
	graphExplorerListArtifacts graphExplorerListMode = "artifacts"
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
	availableGraphs []string
	activeGraphRef  string
	searchMode      graphExplorerSearchMode
	keywordFields   graphExplorerKeywordFields
	vectorField     string
	nodeType        string
	limit           int
	refsDirection   string
	refsScope       string
	navEdge         string
	navDirection    string
	navScope        string
	navDepth        int
	artifactPin     ArtifactListItem
	pinActive       bool
	listMode        graphExplorerListMode
	list            list.Model
	detail          viewport.Model
	artifacts       []ArtifactListItem
	search          *SearchResponse
	searchResults   []SearchResult
	references      *RefsFindResponse
	navigation      *GraphNavResponse
	overview        *ArtifactOverviewResponse
	nodeFull        *NodeFullResponse
	detailTitle     string
	detailText      string
	detailRaw       string
	showRaw         bool
	settingsChoice  int
	actionChoice    int
	lastQuery       string
}

// graphExplorerArtifactItem backs the explorer artifact browser list.
type graphExplorerArtifactItem struct {
	artifact ArtifactListItem
}

// Title renders the primary artifact browser label.
func (i graphExplorerArtifactItem) Title() string {
	label := strings.TrimSpace(i.artifact.ArtifactRef)
	if branch := strings.TrimSpace(i.artifact.Branch); branch != "" {
		label += "@" + branch
	}
	if label == "" {
		label = "<artifact>"
	}
	return label
}

// Description renders secondary artifact metadata for the browser list.
func (i graphExplorerArtifactItem) Description() string {
	parts := make([]string, 0, 3)
	if graphRef := strings.TrimSpace(i.artifact.GraphRef); graphRef != "" {
		parts = append(parts, graphRef)
	}
	if status := strings.TrimSpace(i.artifact.EnrichmentStatus); status != "" {
		parts = append(parts, status)
	}
	if tag := strings.TrimSpace(i.artifact.LatestTag); tag != "" {
		parts = append(parts, "tag "+tag)
	}
	return strings.Join(parts, "  •  ")
}

// FilterValue returns the filter corpus for the artifact browser row.
func (i graphExplorerArtifactItem) FilterValue() string {
	return strings.TrimSpace(i.Title() + " " + i.Description())
}

// graphExplorerNodeItem backs search, refs, and graph-nav list rows.
type graphExplorerNodeItem struct {
	graphRef    string
	id          string
	artifactRef string
	branch      string
	parentID    string
	filePath    string
	blockKind   string
	nodeType    string
	summary     string
	docstring   string
	label       string
	sourceLabel string
}

// Title renders the primary node row label.
func (i graphExplorerNodeItem) Title() string {
	if filePath := strings.TrimSpace(i.filePath); filePath != "" {
		return filePath
	}
	if label := strings.TrimSpace(i.label); label != "" {
		return label
	}
	return strings.TrimSpace(i.id)
}

// Description renders secondary node metadata and snippet text.
func (i graphExplorerNodeItem) Description() string {
	parts := make([]string, 0, 3)
	if source := strings.TrimSpace(i.sourceLabel); source != "" {
		parts = append(parts, source)
	}
	if kind := strings.TrimSpace(i.nodeType); kind != "" {
		parts = append(parts, kind)
	} else if kind := strings.TrimSpace(i.blockKind); kind != "" {
		parts = append(parts, kind)
	}
	snippet := strings.TrimSpace(i.summary)
	if snippet == "" {
		snippet = strings.TrimSpace(i.docstring)
	}
	if snippet != "" {
		parts = append(parts, truncateExplorerSnippet(snippet, 84))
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
	}, " "))
}

// newGraphExplorerState constructs one explorer session with default search controls.
func newGraphExplorerState(graphRefs []string, defaultGraph string) *graphExplorerState {
	graphRefs = dedupeExplorerStrings(graphRefs)
	activeGraph := strings.TrimSpace(defaultGraph)
	if activeGraph == "" && len(graphRefs) > 0 {
		activeGraph = graphRefs[0]
	}
	explorerList := list.New([]list.Item{}, list.NewDefaultDelegate(), 0, 0)
	explorerList.Title = "Results"
	explorerList.SetShowStatusBar(false)
	explorerList.SetShowHelp(false)
	explorerList.SetShowFilter(false)
	explorerList.SetShowPagination(false)
	explorerList.SetFilteringEnabled(false)
	explorerList.DisableQuitKeybindings()
	explorerList.Styles.Title = selectedOptionStyle().Padding(0, 1)
	explorerList.Styles.NoItems = bulletStyle()

	state := &graphExplorerState{
		availableGraphs: graphRefs,
		activeGraphRef:  activeGraph,
		searchMode:      graphExplorerSearchHybrid,
		keywordFields:   defaultGraphExplorerKeywordFields(),
		vectorField:     "summary",
		nodeType:        "block",
		limit:           graphExplorerDefaultLimit,
		refsDirection:   "inbound",
		refsScope:       "artifact",
		navEdge:         "code.depends_on",
		navDirection:    "outbound",
		navScope:        "artifact",
		navDepth:        2,
		listMode:        graphExplorerListArtifacts,
		list:            explorerList,
		detail:          viewport.New(0, 0),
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
	return "Search phrase..."
}

// footerStatus renders the current explorer scope and search settings.
func (e *graphExplorerState) footerStatus() string {
	if e == nil {
		return ""
	}
	parts := []string{
		"mode " + e.searchMode.String(),
		"graph " + e.graphScopeLabel(),
		"node " + strings.TrimSpace(defaultExplorerValue(e.nodeType, "block")),
		"kw " + e.keywordFields.label(),
		"vec " + strings.TrimSpace(defaultExplorerValue(e.vectorField, "summary")),
		"refs " + strings.TrimSpace(defaultExplorerValue(e.refsDirection, "inbound")) + "/" + strings.TrimSpace(defaultExplorerValue(e.refsScope, "artifact")),
		"nav " + strings.TrimSpace(defaultExplorerValue(e.navEdge, "code.depends_on")) + "/" + strings.TrimSpace(defaultExplorerValue(e.navDirection, "outbound")) + fmt.Sprintf("/d%d", e.navDepth),
		fmt.Sprintf("limit %d", e.limit),
	}
	if e.pinActive {
		parts = append(parts, "artifact "+e.artifactPinLabel())
	}
	if e.showRaw {
		parts = append(parts, "raw on")
	}
	if query := strings.TrimSpace(e.lastQuery); query != "" {
		parts = append(parts, "last "+truncateExplorerSnippet(query, 48))
	}
	return strings.Join(parts, "  •  ")
}

// SetSize applies layout constraints to the explorer list and detail panes.
func (e *graphExplorerState) SetSize(width int, height int) {
	if e == nil || width <= 0 || height <= 0 {
		return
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
	listInnerHeight := height - frameHeight
	if listInnerHeight < 4 {
		listInnerHeight = 4
	}
	detailInnerWidth := detailWidth - frameWidth
	if detailInnerWidth < 16 {
		detailInnerWidth = 16
	}
	detailInnerHeight := height - frameHeight
	if detailInnerHeight < 4 {
		detailInnerHeight = 4
	}
	e.list.SetSize(listInnerWidth, listInnerHeight)
	e.detail.Width = detailInnerWidth
	e.detail.Height = detailInnerHeight
	e.refreshDetailViewport()
}

// View renders the split explorer list and inspector panes.
func (e *graphExplorerState) View(listFocused bool, detailFocused bool) string {
	if e == nil {
		return ""
	}
	listPanel := paneFrameStyle(listFocused).Render(strings.TrimRight(e.list.View(), "\n"))
	detailContent := e.detail.View()
	if strings.TrimSpace(detailContent) == "" {
		detailContent = "No explorer detail yet."
	}
	detailPanel := paneFrameStyle(detailFocused).Render(strings.TrimRight(detailContent, "\n"))
	return lipgloss.JoinHorizontal(lipgloss.Top, listPanel, " ", detailPanel)
}

// cycleSearchMode advances to the next search mode.
func (e *graphExplorerState) cycleSearchMode() {
	if e == nil {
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
	e.refreshDetailViewport()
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
	label := strings.TrimSpace(e.artifactPin.ArtifactRef)
	if branch := strings.TrimSpace(e.artifactPin.Branch); branch != "" {
		label += "@" + branch
	}
	return strings.TrimSpace(label)
}

// clearArtifactPin removes the active explorer artifact scope.
func (e *graphExplorerState) clearArtifactPin() {
	if e == nil {
		return
	}
	e.pinActive = false
	e.artifactPin = ArtifactListItem{}
	e.refreshDetailFromSelection()
}

// pinArtifact activates one explorer artifact scope.
func (e *graphExplorerState) pinArtifact(item ArtifactListItem) {
	if e == nil {
		return
	}
	e.pinActive = true
	e.artifactPin = item
	e.refreshDetailFromSelection()
}

// setArtifacts stores artifact rows and switches the explorer list into artifact mode.
func (e *graphExplorerState) setArtifacts(response ArtifactListResponse) {
	if e == nil {
		return
	}
	e.artifacts = append([]ArtifactListItem{}, response.Artifacts...)
	e.listMode = graphExplorerListArtifacts
	e.rebuildList()
	e.refreshDetailFromSelection()
}

// setSearchResults stores search rows and switches the explorer list into search mode.
func (e *graphExplorerState) setSearchResults(response SearchResponse) {
	if e == nil {
		return
	}
	e.search = &response
	e.searchResults = append([]SearchResult{}, response.Results...)
	e.references = nil
	e.navigation = nil
	e.listMode = graphExplorerListSearch
	e.rebuildList()
	e.refreshDetailFromSelection()
}

// setReferences stores refs.find rows and switches the explorer list into references mode.
func (e *graphExplorerState) setReferences(response RefsFindResponse) {
	if e == nil {
		return
	}
	e.references = &response
	e.listMode = graphExplorerListReferences
	e.rebuildList()
	e.detailTitle = "References"
	e.detailText = strings.Join(renderExplorerReferencesSummary(response), "\n")
	e.detailRaw = prettyExplorerJSON(response.Response)
	e.refreshDetailViewport()
}

// setNavigation stores graph.nav rows and switches the explorer list into navigation mode.
func (e *graphExplorerState) setNavigation(response GraphNavResponse) {
	if e == nil {
		return
	}
	e.navigation = &response
	e.listMode = graphExplorerListNavigation
	e.rebuildList()
	e.detailTitle = "Traversal"
	e.detailText = strings.Join(renderExplorerNavigationSummary(response), "\n")
	e.detailRaw = prettyExplorerJSON(response.Response)
	e.refreshDetailViewport()
}

// setOverview stores the latest artifact overview document for the inspector.
func (e *graphExplorerState) setOverview(response ArtifactOverviewResponse) {
	if e == nil {
		return
	}
	e.overview = &response
	e.detailTitle = "Artifact overview"
	e.detailText = strings.Join(renderExplorerOverviewSummary(response), "\n")
	e.detailRaw = prettyExplorerJSON(response.Response)
	e.refreshDetailViewport()
}

// setNodeFull stores the latest node expansion document for the inspector.
func (e *graphExplorerState) setNodeFull(response NodeFullResponse) {
	if e == nil {
		return
	}
	e.nodeFull = &response
	e.detailTitle = "Node detail"
	e.detailText = strings.Join(renderExplorerNodeFullSummary(response), "\n")
	e.detailRaw = prettyExplorerJSON(response.Response)
	e.refreshDetailViewport()
}

// rebuildList regenerates the explorer list rows for the active list mode.
func (e *graphExplorerState) rebuildList() {
	if e == nil {
		return
	}
	var items []list.Item
	switch e.listMode {
	case graphExplorerListSearch:
		e.list.Title = "Results"
		for _, result := range e.searchResults {
			items = append(items, graphExplorerNodeItem{
				graphRef:    strings.TrimSpace(result.GraphRef),
				id:          strings.TrimSpace(result.ID),
				artifactRef: strings.TrimSpace(result.ArtifactRef),
				branch:      strings.TrimSpace(result.Branch),
				parentID:    strings.TrimSpace(result.ParentID),
				filePath:    strings.TrimSpace(result.FilePath),
				blockKind:   strings.TrimSpace(result.BlockKind),
				nodeType:    strings.TrimSpace(result.NodeType),
				summary:     strings.TrimSpace(result.Summary),
				docstring:   strings.TrimSpace(result.Docstring),
				sourceLabel: renderExplorerSearchMetadataLabel(result.Metadata),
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
					sourceLabel: "refs",
				})
			}
		}
	case graphExplorerListNavigation:
		e.list.Title = "Traversal"
		if e.navigation != nil {
			for _, item := range e.navigation.Results {
				items = append(items, graphExplorerNodeItem{
					graphRef:    strings.TrimSpace(e.navigation.GraphRef),
					id:          strings.TrimSpace(item.ID),
					artifactRef: strings.TrimSpace(item.ArtifactRef),
					branch:      strings.TrimSpace(item.Branch),
					parentID:    strings.TrimSpace(item.ParentID),
					filePath:    strings.TrimSpace(item.FilePath),
					blockKind:   strings.TrimSpace(item.BlockKind),
					sourceLabel: "nav",
				})
			}
		}
	default:
		e.list.Title = "Artifacts"
		for _, item := range e.artifacts {
			items = append(items, graphExplorerArtifactItem{artifact: item})
		}
	}
	e.list.SetItems(items)
	if len(items) > 0 && e.list.Index() >= len(items) {
		e.list.Select(len(items) - 1)
	}
}

// refreshDetailFromSelection rebuilds the default inspector view from the current list selection.
func (e *graphExplorerState) refreshDetailFromSelection() {
	if e == nil {
		return
	}
	switch e.listMode {
	case graphExplorerListSearch:
		item, ok := e.list.SelectedItem().(graphExplorerNodeItem)
		if !ok {
			e.detailTitle = "Search detail"
			e.detailText = "Run a search to inspect graph results."
			e.detailRaw = ""
			e.refreshDetailViewport()
			return
		}
		e.detailTitle = "Search detail"
		e.detailText = strings.Join(renderExplorerNodeSummary(item, e.pinActive, e.artifactPinLabel()), "\n")
		if e.search != nil {
			e.detailRaw = prettyExplorerJSON(e.search.Response)
		} else {
			e.detailRaw = ""
		}
	case graphExplorerListReferences:
		item, ok := e.list.SelectedItem().(graphExplorerNodeItem)
		if !ok {
			e.detailTitle = "References"
			e.detailText = "Run a reference query to inspect callers and reverse edges."
			e.detailRaw = ""
			e.refreshDetailViewport()
			return
		}
		e.detailTitle = "Reference detail"
		e.detailText = strings.Join(renderExplorerNodeSummary(item, e.pinActive, e.artifactPinLabel()), "\n")
		if e.references != nil {
			e.detailRaw = prettyExplorerJSON(e.references.Response)
		}
	case graphExplorerListNavigation:
		item, ok := e.list.SelectedItem().(graphExplorerNodeItem)
		if !ok {
			e.detailTitle = "Traversal"
			e.detailText = "Run a traversal to inspect connected graph nodes."
			e.detailRaw = ""
			e.refreshDetailViewport()
			return
		}
		e.detailTitle = "Traversal detail"
		e.detailText = strings.Join(renderExplorerNodeSummary(item, e.pinActive, e.artifactPinLabel()), "\n")
		if e.navigation != nil {
			e.detailRaw = prettyExplorerJSON(e.navigation.Response)
		}
	default:
		item, ok := e.list.SelectedItem().(graphExplorerArtifactItem)
		if !ok {
			e.detailTitle = "Artifacts"
			e.detailText = "Browse artifacts, pin one, or search across the selected graph scope."
			e.detailRaw = ""
			e.refreshDetailViewport()
			return
		}
		e.detailTitle = "Artifact detail"
		e.detailText = strings.Join(renderExplorerArtifactSummary(item.artifact, e.pinActive, e.artifactPinLabel()), "\n")
		e.detailRaw = ""
	}
	e.refreshDetailViewport()
}

// refreshDetailViewport updates the rendered inspector viewport from the active detail buffers.
func (e *graphExplorerState) refreshDetailViewport() {
	if e == nil {
		return
	}
	body := strings.TrimSpace(e.detailText)
	if e.showRaw && strings.TrimSpace(e.detailRaw) != "" {
		body = strings.TrimSpace(e.detailRaw)
	}
	if body == "" {
		body = "No explorer detail yet."
	}
	content := titleStyle().Render(strings.TrimSpace(defaultExplorerValue(e.detailTitle, "Explorer"))) + "\n\n" + body
	e.detail.SetContent(content)
	e.detail.GotoTop()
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

// renderExplorerArtifactSummary builds the default inspector lines for one artifact row.
func renderExplorerArtifactSummary(item ArtifactListItem, pinActive bool, pinLabel string) []string {
	lines := []string{
		fmt.Sprintf("Graph: %s", defaultExplorerValue(item.GraphRef, "<none>")),
		fmt.Sprintf("Artifact: %s", defaultExplorerValue(item.ArtifactRef, "<none>")),
		fmt.Sprintf("Branch: %s", defaultExplorerValue(item.Branch, "<none>")),
		fmt.Sprintf("Snapshots: current=%d ingest=%d", item.CurrentSnapshot, item.IngestSnapshot),
		fmt.Sprintf("Tag: %s", defaultExplorerValue(item.LatestTag, "<none>")),
		fmt.Sprintf("Release: %s", defaultExplorerValue(item.LatestRelease, "<none>")),
		fmt.Sprintf("Enrichment: %s", defaultExplorerValue(item.EnrichmentStatus, "<none>")),
		fmt.Sprintf("Summary available: %t", item.SummaryAvailable),
		fmt.Sprintf("Processed: %s", defaultExplorerValue(item.ProcessedAt, "<none>")),
	}
	if pinActive {
		lines = append(lines, fmt.Sprintf("Pinned: %s", defaultExplorerValue(pinLabel, "<none>")))
	}
	return lines
}

// renderExplorerNodeSummary builds the default inspector lines for one node row.
func renderExplorerNodeSummary(item graphExplorerNodeItem, pinActive bool, pinLabel string) []string {
	lines := []string{
		fmt.Sprintf("Graph: %s", defaultExplorerValue(item.graphRef, "<none>")),
		fmt.Sprintf("Artifact: %s", defaultExplorerValue(item.artifactRef, "<none>")),
		fmt.Sprintf("Branch: %s", defaultExplorerValue(item.branch, "<none>")),
		fmt.Sprintf("Node ID: %s", defaultExplorerValue(item.id, "<none>")),
		fmt.Sprintf("Node type: %s", defaultExplorerValue(item.nodeType, defaultExplorerValue(item.blockKind, "<none>"))),
		fmt.Sprintf("File: %s", defaultExplorerValue(item.filePath, "<none>")),
	}
	if summary := strings.TrimSpace(item.summary); summary != "" {
		lines = append(lines, "", "Summary:", truncateExplorerSnippet(summary, 240))
	} else if docstring := strings.TrimSpace(item.docstring); docstring != "" {
		lines = append(lines, "", "Docstring:", truncateExplorerSnippet(docstring, 240))
	}
	if pinActive {
		lines = append(lines, "", fmt.Sprintf("Pinned: %s", defaultExplorerValue(pinLabel, "<none>")))
	}
	return lines
}

// renderExplorerReferencesSummary builds inspector lines for refs.find responses.
func renderExplorerReferencesSummary(response RefsFindResponse) []string {
	lines := []string{
		fmt.Sprintf("Graph: %s", defaultExplorerValue(response.GraphRef, "<none>")),
		fmt.Sprintf("Artifact: %s", defaultExplorerValue(response.ArtifactRef, "<none>")),
		fmt.Sprintf("Branch: %s", defaultExplorerValue(response.Branch, "<none>")),
		fmt.Sprintf("Node: %s", defaultExplorerValue(response.NodeID, "<none>")),
		fmt.Sprintf("References: %d unique (%d duplicates)", response.Dedupe.Unique, response.Dedupe.Duplicates),
	}
	if response.Root != nil {
		lines = append(lines, fmt.Sprintf("Root file: %s", defaultExplorerValue(response.Root.FilePath, "<none>")))
	}
	return lines
}

// renderExplorerNavigationSummary builds inspector lines for graph.nav responses.
func renderExplorerNavigationSummary(response GraphNavResponse) []string {
	return []string{
		fmt.Sprintf("Graph: %s", defaultExplorerValue(response.GraphRef, "<none>")),
		fmt.Sprintf("Artifact: %s", defaultExplorerValue(response.ArtifactRef, "<none>")),
		fmt.Sprintf("Branch: %s", defaultExplorerValue(response.Branch, "<none>")),
		fmt.Sprintf("Node: %s", defaultExplorerValue(response.NodeID, "<none>")),
		fmt.Sprintf("Edge: %s", defaultExplorerValue(response.Edge, "<none>")),
		fmt.Sprintf("Direction: %s", defaultExplorerValue(response.Direction, "outbound")),
		fmt.Sprintf("Traversal scope: %s", defaultExplorerValue(response.TraversalScope, "artifact")),
		fmt.Sprintf("Depth: %d  Limit: %d", response.Depth, response.Limit),
		fmt.Sprintf("Traversal rows: %d unique (%d duplicates)", response.Dedupe.Unique, response.Dedupe.Duplicates),
	}
}

// renderExplorerOverviewSummary builds inspector lines for artifact overview responses.
func renderExplorerOverviewSummary(response ArtifactOverviewResponse) []string {
	return []string{
		fmt.Sprintf("Graph: %s", defaultExplorerValue(response.GraphRef, "<none>")),
		fmt.Sprintf("Artifact: %s", defaultExplorerValue(response.ArtifactRef, "<none>")),
		fmt.Sprintf("Branch: %s", defaultExplorerValue(response.Branch, "<none>")),
		fmt.Sprintf("Limit: %d", response.Limit),
		fmt.Sprintf("Include summary: %t", response.IncludeSummary),
		"",
		"Raw overview is available in raw mode.",
	}
}

// renderExplorerNodeFullSummary builds inspector lines for node.full responses.
func renderExplorerNodeFullSummary(response NodeFullResponse) []string {
	return []string{
		fmt.Sprintf("Graph: %s", defaultExplorerValue(response.GraphRef, "<none>")),
		fmt.Sprintf("Artifact: %s", defaultExplorerValue(response.ArtifactRef, "<none>")),
		fmt.Sprintf("Branch: %s", defaultExplorerValue(response.Branch, "<none>")),
		fmt.Sprintf("Node: %s", defaultExplorerValue(response.NodeID, "<none>")),
		fmt.Sprintf("Traversal scope: %s", defaultExplorerValue(response.TraversalScope, "artifact")),
		fmt.Sprintf("Limit: %d", response.Limit),
		"",
		"Raw node payload is available in raw mode.",
	}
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
