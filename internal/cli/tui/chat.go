// Package tui provides the Bubble Tea-driven interactive UI and explorer workflow for Hylla.
package tui

import (
	"context"
	"fmt"
	"reflect"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"
	"unicode"

	"github.com/charmbracelet/bubbles/list"
	"github.com/charmbracelet/bubbles/spinner"
	"github.com/charmbracelet/bubbles/textarea"
	"github.com/charmbracelet/bubbles/textinput"
	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"
	"github.com/charmbracelet/lipgloss"
	"github.com/charmbracelet/x/ansi"
	"github.com/evanmschultz/hylla/internal/core"
)

type chatKind string

const (
	chatKindGraph          chatKind = "graph"
	chatKindGraphExplorer  chatKind = "graph-explorer"
	chatKindGettingStarted chatKind = "getting-started"
	// chatPendingStepLimit caps visible in-flight progress rows.
	chatPendingStepLimit = 4
	// chatPendingTraceLimit caps persisted per-request progress trace rows.
	chatPendingTraceLimit = 48
	// chatStreamMetaPrefix marks non-text streaming metadata chunks.
	chatStreamMetaPrefix = "[hylla-stream:"
	// chatStreamMetaSuffix terminates non-text streaming metadata chunks.
	chatStreamMetaSuffix = "]"
	// processLogsFooterInnerHeight reserves two footer rows for filter input + status.
	processLogsFooterInnerHeight = 2
	// conversationFooterInnerHeight keeps the standard chat composer height stable.
	conversationFooterInnerHeight = 3
	// explorerFooterInnerHeight keeps the explorer composer plus one status row stable.
	explorerFooterInnerHeight = 4
	// modalIDLogsFilterSettings identifies the process log filter settings modal.
	modalIDLogsFilterSettings = "logs-filter-settings"
	// modalIDProcessLogLinePicker identifies the filtered process log line picker modal.
	modalIDProcessLogLinePicker = "process-log-line-picker"
	// modalIDProcessLogLineDetail identifies the wrapped full-line detail modal.
	modalIDProcessLogLineDetail = "process-log-line-detail"
	// processActionTimeout bounds one stop/dismiss service operation in async commands.
	processActionTimeout = 10 * time.Second
)

var processLogStructuredLinePattern = regexp.MustCompile(`^\S+\s+([A-Z]{4,5})\s+([^:]+):\s+(.*)$`)

// compactProcessLogEntry captures the semantic pieces rendered in compact log mode.
type compactProcessLogEntry struct {
	Level  string
	Prefix string
	Stem   string
	Counts []compactProcessLogToken
	Extra  []string
	Fields map[string]string
}

// compactProcessLogToken stores one compact count or progress token.
type compactProcessLogToken struct {
	Key   string
	Value string
}

// processLogMatchMode identifies the active text match strategy for process logs.
type processLogMatchMode int

const (
	// processLogMatchSubstring enables case-insensitive substring matching.
	processLogMatchSubstring processLogMatchMode = iota
	// processLogMatchFuzzy enables subsequence fuzzy matching.
	processLogMatchFuzzy
)

// String renders the user-facing match-mode label.
func (m processLogMatchMode) String() string {
	switch m {
	case processLogMatchFuzzy:
		return "fuzzy"
	default:
		return "substring"
	}
}

// processLogDisplayMode identifies whether the viewport shows compact or raw log lines.
type processLogDisplayMode int

const (
	// processLogDisplayCompact renders compact, reordered process log lines.
	processLogDisplayCompact processLogDisplayMode = iota
	// processLogDisplayRaw renders the original raw log lines.
	processLogDisplayRaw
)

// String renders the user-facing display mode label.
func (m processLogDisplayMode) String() string {
	switch m {
	case processLogDisplayRaw:
		return "raw"
	default:
		return "compact"
	}
}

// processLogLevel identifies one coarse log level bucket for filtering.
type processLogLevel int

const (
	// processLogLevelInfo identifies INFO-level lines.
	processLogLevelInfo processLogLevel = iota
	// processLogLevelWarn identifies WARN-level lines.
	processLogLevelWarn
	// processLogLevelError identifies ERROR-level lines.
	processLogLevelError
	// processLogLevelDebug identifies DEBUG-level lines.
	processLogLevelDebug
	// processLogLevelFatal identifies FATAL-level lines.
	processLogLevelFatal
	// processLogLevelOther identifies lines without a recognized level marker.
	processLogLevelOther
)

// processLogLevelFilters tracks per-level visibility toggles for process logs.
type processLogLevelFilters struct {
	ShowInfo  bool
	ShowWarn  bool
	ShowError bool
	ShowDebug bool
	ShowFatal bool
	ShowOther bool
}

// defaultProcessLogLevelFilters returns the default "show all levels" filter set.
func defaultProcessLogLevelFilters() processLogLevelFilters {
	return processLogLevelFilters{
		ShowInfo:  true,
		ShowWarn:  true,
		ShowError: true,
		ShowDebug: true,
		ShowFatal: true,
		ShowOther: true,
	}
}

// includes reports whether one detected level should remain visible.
func (f processLogLevelFilters) includes(level processLogLevel) bool {
	switch level {
	case processLogLevelInfo:
		return f.ShowInfo
	case processLogLevelWarn:
		return f.ShowWarn
	case processLogLevelError:
		return f.ShowError
	case processLogLevelDebug:
		return f.ShowDebug
	case processLogLevelFatal:
		return f.ShowFatal
	default:
		return f.ShowOther
	}
}

// enabledCount returns how many level toggles are currently enabled.
func (f processLogLevelFilters) enabledCount() int {
	count := 0
	if f.ShowInfo {
		count++
	}
	if f.ShowWarn {
		count++
	}
	if f.ShowError {
		count++
	}
	if f.ShowDebug {
		count++
	}
	if f.ShowFatal {
		count++
	}
	if f.ShowOther {
		count++
	}
	return count
}

type chatMessage struct {
	Role    string
	Content string
}

type chatSession struct {
	ID         string
	Title      string
	Kind       chatKind
	Explorer   *graphExplorerState
	MCPServers []string
	GraphRefs  []string
	Provider   string
	Model      string
	Messages   []chatMessage
	Viewport   viewport.Model
	LastRender int
	Guide      string
	Pending    bool
	// PendingStatus contains the latest progress summary for the current request.
	PendingStatus string
	// PendingSteps contains recent progress events while a request is running.
	PendingSteps []string
	// PendingStreamed reports whether the current in-flight response emitted text deltas.
	PendingStreamed bool
	// PendingTrace captures the full bounded progress trace for the in-flight request.
	PendingTrace []string
	// PendingProgressLive reports whether progress events were persisted live into chat history.
	PendingProgressLive bool
	// ExplorerRequestSeq increments for each explorer request issued by this session.
	ExplorerRequestSeq int
	// ExplorerPendingRequestID stores the active explorer request generation.
	ExplorerPendingRequestID int
	// ExplorerRefreshInPlace reports whether the active refresh request should preserve focus and location.
	ExplorerRefreshInPlace bool
	// ExplorerRefreshRequestID stores the explorer request generation reserved for in-place refresh.
	ExplorerRefreshRequestID int
	// ExplorerRefreshQueued reports whether a background refresh should run after the current pending request completes.
	ExplorerRefreshQueued bool
	// ExplorerLastAppliedRequestID stores the newest explorer response applied to this session.
	ExplorerLastAppliedRequestID int
}

type chatStore struct {
	sessions []*chatSession
	active   int
	nextID   int
}

func newChatStore() *chatStore {
	return &chatStore{active: -1}
}

func (s *chatStore) count() int {
	if s == nil {
		return 0
	}
	return len(s.sessions)
}

func (s *chatStore) activeSession() *chatSession {
	if s == nil || s.active < 0 || s.active >= len(s.sessions) {
		return nil
	}
	return s.sessions[s.active]
}

func (s *chatStore) setActive(index int) {
	if s == nil {
		return
	}
	if index < 0 || index >= len(s.sessions) {
		return
	}
	s.active = index
}

// setActiveByID selects the chat session matching the provided ID.
func (s *chatStore) setActiveByID(id string) {
	if s == nil {
		return
	}
	for idx, session := range s.sessions {
		if session.ID == id {
			s.active = idx
			return
		}
	}
}

func (s *chatStore) add(session *chatSession) {
	if s == nil || session == nil {
		return
	}
	s.sessions = append(s.sessions, session)
	s.active = len(s.sessions) - 1
}

func (s *chatStore) removeActive() {
	if s == nil || s.active < 0 || s.active >= len(s.sessions) {
		return
	}
	s.sessions = append(s.sessions[:s.active], s.sessions[s.active+1:]...)
	if len(s.sessions) == 0 {
		s.active = -1
		return
	}
	if s.active >= len(s.sessions) {
		s.active = len(s.sessions) - 1
	}
}

// sessionByID returns the session for a stable ID.
func (s *chatStore) sessionByID(id string) *chatSession {
	if s == nil {
		return nil
	}
	id = strings.TrimSpace(id)
	if id == "" {
		return nil
	}
	for _, session := range s.sessions {
		if session != nil && session.ID == id {
			return session
		}
	}
	return nil
}

// sessionByKind returns the first session matching the requested workspace kind.
func (s *chatStore) sessionByKind(kind chatKind) *chatSession {
	if s == nil {
		return nil
	}
	for _, session := range s.sessions {
		if session != nil && session.Kind == kind {
			return session
		}
	}
	return nil
}

// chatListItem models a chat sidebar entry.
type chatListItem struct {
	id    string
	title string
}

// Title returns the list item title.
func (i chatListItem) Title() string { return i.title }

// Description returns the list item description.
func (i chatListItem) Description() string { return "" }

// FilterValue returns the filter value for list searches.
func (i chatListItem) FilterValue() string { return i.title }

// processListItem models a process entry in the sidebar.
type processListItem struct {
	kind        string
	id          string
	title       string
	status      string
	logFilePath string
	logs        LogBuffer
}

// Title returns the list item title.
func (i processListItem) Title() string { return i.title }

// Description returns the list item description.
func (i processListItem) Description() string { return "" }

// FilterValue returns the filter value for list searches.
func (i processListItem) FilterValue() string { return i.title }

// processRowAction identifies the primary management action for one process row.
type processRowAction string

const (
	// processRowActionNone reports that no process action is available.
	processRowActionNone processRowAction = ""
	// processRowActionStop indicates active process rows should be stopped.
	processRowActionStop processRowAction = "stop"
	// processRowActionDismiss indicates terminal process rows should be dismissed.
	processRowActionDismiss processRowAction = "dismiss"
)

// processRowActionForItem resolves the row action for one process list item.
func processRowActionForItem(item processListItem) processRowAction {
	return processRowActionForKindStatus(item.kind, item.status)
}

// processRowActionForKindStatus resolves stop vs dismiss behavior from process kind/status.
func processRowActionForKindStatus(kind string, status string) processRowAction {
	kind = strings.TrimSpace(strings.ToLower(kind))
	if kind == "" || kind == "none" {
		return processRowActionNone
	}
	status = strings.TrimSpace(strings.ToLower(status))
	switch kind {
	case "mcp":
		if isMCPProcessTerminalStatus(status) {
			return processRowActionDismiss
		}
	case "ingest":
		if isIngestProcessTerminalStatus(status) {
			return processRowActionDismiss
		}
	default:
		return processRowActionNone
	}
	return processRowActionStop
}

// isMCPProcessTerminalStatus reports whether one MCP lifecycle status is terminal.
func isMCPProcessTerminalStatus(status string) bool {
	switch strings.TrimSpace(strings.ToLower(status)) {
	case "stopped", "error":
		return true
	default:
		return false
	}
}

// isIngestProcessTerminalStatus reports whether one ingest lifecycle status is terminal.
func isIngestProcessTerminalStatus(status string) bool {
	switch strings.TrimSpace(strings.ToLower(status)) {
	case "stopped", "completed", "error":
		return true
	default:
		return false
	}
}

// workspaceView identifies the active main viewport mode.
type workspaceView int

const (
	// workspaceViewConversation renders the active chat transcript.
	workspaceViewConversation workspaceView = iota
	// workspaceViewProcessLogs renders logs for the active process.
	workspaceViewProcessLogs
)

// String renders the user-facing workspace view label for diagnostics.
func (v workspaceView) String() string {
	switch v {
	case workspaceViewProcessLogs:
		return "process-logs"
	default:
		return "conversation"
	}
}

// chatScreen renders chat sessions with a sidebar.
type chatScreen struct {
	service  Service
	store    *chatStore
	textarea textarea.Model
	// logsFilterInput captures in-memory process log filtering input.
	logsFilterInput textinput.Model
	// logsMatchMode controls whether text filtering uses substring or fuzzy matching.
	logsMatchMode processLogMatchMode
	// logsLevelFilters controls which detected log levels remain visible.
	logsLevelFilters processLogLevelFilters
	chatList         list.Model
	procList         list.Model
	width            int
	height           int
	focus            chatFocus
	renderer         markdownRenderer
	sidebarW         int
	spinner          spinner.Model
	stream           *chatStreamState
	view             workspaceView
	logView          viewport.Model
	// activeProcessKind identifies the selected process type ("workspace", "mcp", or "ingest").
	activeProcessKind string
	// activeProcessID identifies the selected process instance.
	activeProcessID string
	// activeProcessTitle is the selected process title shown in the process log header.
	activeProcessTitle string
	// activeProcessLogs points at the selected process log buffer.
	activeProcessLogs LogBuffer
	// activeProcessLogFile stores the selected process log file path when available.
	activeProcessLogFile string
	// rawProcessLogLines holds the selected process log snapshot split into lines.
	rawProcessLogLines []string
	// filteredProcessLogText contains the currently filtered logs shown in the viewport.
	filteredProcessLogText string
	// filteredProcessLogLines is the count of currently visible filtered lines.
	filteredProcessLogLines int
	// totalProcessLogLines is the total line count before filtering.
	totalProcessLogLines int
	// filteredRawProcessLogLines contains the currently visible filtered raw lines.
	filteredRawProcessLogLines []string
	// logsDisplayMode controls whether the viewport shows compact or raw lines.
	logsDisplayMode processLogDisplayMode
	// logsFilterActive reports whether the process log filter input currently owns key events.
	logsFilterActive bool
	// logsCopyStatus contains short feedback after copy attempts.
	logsCopyStatus string
	// logsFilterModalActive reports whether filter settings are being edited in a modal.
	logsFilterModalActive bool
	// logsFilterModalSelection tracks the selected filter row while modal editing is active.
	logsFilterModalSelection int
	// logsFilterModalMode stores the in-progress match mode edited in the modal.
	logsFilterModalMode processLogMatchMode
	// logsFilterModalLevels stores in-progress level toggles edited in the modal.
	logsFilterModalLevels processLogLevelFilters
	// logsFilterModalDisplayMode stores the in-progress display mode edited in the modal.
	logsFilterModalDisplayMode processLogDisplayMode
	// copyLogsFn allows tests to stub clipboard behavior.
	copyLogsFn func(text string) error
	// lastSidebarLayoutLog deduplicates sidebar layout diagnostics.
	lastSidebarLayoutLog string
	// lastExplorerLayoutLog deduplicates explorer layout diagnostics.
	lastExplorerLayoutLog string
	// inspectStates tracks inspect lifecycle state and artifact identity so terminal transitions can refresh the matching explorer data.
	inspectStates map[string]inspectRefreshState
}

type inspectRefreshState struct {
	State       string
	ArtifactRef string
}

type chatFocus int

const (
	chatFocusChats chatFocus = iota
	chatFocusProcesses
	chatFocusViewport
	chatFocusInput
	chatFocusExplorerList
	chatFocusExplorerDetail
	// chatDefaultMaxTokens is used when chat.max_tokens is unset or invalid.
	chatDefaultMaxTokens = 8192
)

// String renders the user-facing focus label for diagnostics.
func (f chatFocus) String() string {
	switch f {
	case chatFocusChats:
		return "chats"
	case chatFocusProcesses:
		return "processes"
	case chatFocusViewport:
		return "viewport"
	case chatFocusInput:
		return "input"
	case chatFocusExplorerList:
		return "explorer-list"
	case chatFocusExplorerDetail:
		return "explorer-detail"
	default:
		return "unknown"
	}
}

// chatStreamState tracks incremental assistant rendering.
type chatStreamState struct {
	SessionID string
	Runes     []rune
	Offset    int
}

// chatStreamTickMsg advances streamed assistant rendering.
type chatStreamTickMsg struct{}

// chatWorkerEventKind identifies async chat worker event categories.
type chatWorkerEventKind int

const (
	// chatWorkerEventProgress represents an in-flight progress update.
	chatWorkerEventProgress chatWorkerEventKind = iota
	// chatWorkerEventDelta represents one streamed text delta.
	chatWorkerEventDelta
	// chatWorkerEventDone represents a completed response or error.
	chatWorkerEventDone
)

// chatWorkerEvent carries one async chat worker update.
type chatWorkerEvent struct {
	Kind     chatWorkerEventKind
	Progress string
	Delta    string
	Response string
	Err      error
}

// chatWorkerEventMsg wraps one worker event with its source stream.
type chatWorkerEventMsg struct {
	SessionID string
	Stream    <-chan chatWorkerEvent
	Event     chatWorkerEvent
}

// chatWorkerClosedMsg reports that a worker event stream has closed.
type chatWorkerClosedMsg struct {
	SessionID string
}

// processLogsCopiedMsg reports completion of one filtered-log copy operation.
type processLogsCopiedMsg struct {
	CopiedLines int
	Err         error
}

// processActionResultMsg reports completion of one async process-management action.
type processActionResultMsg struct {
	Action processRowAction
	Kind   string
	ID     string
	Err    error
}

// explorerResponseKind identifies one typed explorer service operation.
type explorerResponseKind string

const (
	explorerResponseArtifacts explorerResponseKind = "artifacts"
	explorerResponseSearch    explorerResponseKind = "search"
	explorerResponseOverview  explorerResponseKind = "overview"
	explorerResponseNodeFull  explorerResponseKind = "node-full"
	explorerResponseRefs      explorerResponseKind = "refs"
	explorerResponseNav       explorerResponseKind = "nav"
	// explorerResponseStructure reports one structural up/down browse result.
	explorerResponseStructure explorerResponseKind = "structure"
)

// explorerResponseMsg returns one async explorer service result to the workspace.
type explorerResponseMsg struct {
	SessionID string
	RequestID int
	Kind      explorerResponseKind
	Artifacts ArtifactListResponse
	Search    SearchResponse
	Overview  ArtifactOverviewResponse
	NodeFull  NodeFullResponse
	// NodeFullFocusDetail reports whether this node.full response should move focus into the inspector pane.
	NodeFullFocusDetail bool
	Refs                RefsFindResponse
	// RefsContext records the source row that triggered refs traversal when the backend omits Root.
	RefsContext graphExplorerNodeItem
	Nav         GraphNavResponse
	// NavContext records the source row that triggered graph traversal.
	NavContext graphExplorerNodeItem
	Structure  GraphNavResponse
	// StructureDirection records inbound or outbound structural traversal.
	StructureDirection string
	// StructureContext records the source row that triggered the structural browse request.
	StructureContext graphExplorerNodeItem
	// StructurePreserveHistory keeps structural up-transitions from fabricating a down-browse history stack.
	StructurePreserveHistory bool
	Err                      error
}

// newChatScreen constructs the chat view.
func newChatScreen(service Service, store *chatStore) screen {
	ta := textarea.New()
	ta.Placeholder = "Send a message..."
	ta.Focus()
	ta.Prompt = "┃ "
	ta.CharLimit = 4000
	ta.SetHeight(3)
	ta.ShowLineNumbers = false
	ta.KeyMap.InsertNewline.SetEnabled(false)

	filter := textinput.New()
	filter.Prompt = "Filter logs: "
	filter.Placeholder = "substring"
	filter.CharLimit = 512

	chatList := list.New([]list.Item{}, list.NewDefaultDelegate(), 0, 0)
	chatList.Title = "Chats"
	chatList.SetShowStatusBar(false)
	chatList.SetShowHelp(false)
	chatList.SetShowFilter(false)
	chatList.SetShowPagination(false)
	chatList.SetFilteringEnabled(false)
	chatList.DisableQuitKeybindings()
	chatList.Styles.Title = selectedOptionStyle().Padding(0, 1)
	chatList.Styles.NoItems = bulletStyle()

	procList := list.New([]list.Item{}, list.NewDefaultDelegate(), 0, 0)
	procList.Title = "Processes"
	procList.SetShowStatusBar(false)
	procList.SetShowHelp(false)
	procList.SetShowFilter(false)
	procList.SetShowPagination(false)
	procList.SetFilteringEnabled(false)
	procList.DisableQuitKeybindings()
	procList.Styles.Title = selectedOptionStyle().Padding(0, 1)
	procList.Styles.NoItems = bulletStyle()

	spin := spinner.New()
	spin.Spinner = spinner.Dot

	screen := &chatScreen{
		service:                    service,
		store:                      store,
		textarea:                   ta,
		logsFilterInput:            filter,
		logsDisplayMode:            processLogDisplayCompact,
		logsMatchMode:              processLogMatchSubstring,
		logsLevelFilters:           defaultProcessLogLevelFilters(),
		logsFilterModalDisplayMode: processLogDisplayCompact,
		logsFilterModalMode:        processLogMatchSubstring,
		logsFilterModalLevels:      defaultProcessLogLevelFilters(),
		chatList:                   chatList,
		procList:                   procList,
		focus:                      chatFocusInput,
		spinner:                    spin,
		view:                       workspaceViewConversation,
		logView:                    viewport.New(0, 0),
		copyLogsFn:                 copyTextToClipboard,
		inspectStates:              make(map[string]inspectRefreshState),
	}
	screen.logView.MouseWheelEnabled = true
	screen.logView.MouseWheelDelta = 3
	screen.logsFilterInput.Blur()
	screen.syncLists()
	screen.syncComposerForActiveSession()
	return screen
}

func (c *chatScreen) ID() screenID {
	return screenChat
}

func (c *chatScreen) Init() tea.Cmd {
	return tea.Batch(textarea.Blink, logTick())
}

func (c *chatScreen) SetSize(width, height int) {
	if c.width == width && c.height == height {
		return
	}
	c.width = width
	c.height = height
	c.sidebarW = clampSidebarWidth(width)
	c.resizeLists()
	c.textarea.SetWidth(c.chatInnerWidth())
	if c.view == workspaceViewProcessLogs {
		c.resizeLogsFilterInput()
		c.resizeLogViewport()
	}
	c.ensureViewport()
}

func (c *chatScreen) Help() string {
	if c.view == workspaceViewProcessLogs {
		switch c.focus {
		case chatFocusChats, chatFocusProcesses:
			return renderHelpLine(c.width, keyUpDownMove, keyEnterSelect, keyLogsFilter, keyLogsOptions, keyLogsCopy, keyManage, keyKill, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit)
		default:
			return renderHelpLine(c.width, keyUpDownScroll, keyLogsFilter, keyLogsOptions, keyLogsCopy, keyManage, keyKill, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit)
		}
	}
	if session := c.store.activeSession(); session != nil && session.Kind == chatKindGraphExplorer {
		switch c.focus {
		case chatFocusChats, chatFocusProcesses:
			return renderHelpLine(c.width, keyUpDownMove, keyEnterSelect, keyManage, keyKill, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit)
		case chatFocusExplorerList:
			return renderHelpLine(c.width, keyUpDownMove, keyEnterSelect, keyExplorerTraverse, keyExplorerBack, keyExplorerGraphIn, keyExplorerGraphOut, keyExplorerFilter, keyExplorerActions, keyExplorerSettings, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit)
		case chatFocusExplorerDetail:
			return renderHelpLine(c.width, keyUpDownScroll, keyExplorerGraphIn, keyExplorerGraphOut, keyExplorerActions, keyExplorerSettings, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit)
		default:
			return renderHelpLine(c.width, keyEnterSend, keyExplorerSettings, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit)
		}
	}
	switch c.focus {
	case chatFocusChats, chatFocusProcesses:
		return renderHelpLine(c.width, keyUpDownMove, keyEnterSelect, keyManage, keyKill, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit)
	case chatFocusViewport:
		return renderHelpLine(c.width, keyUpDownScroll, keyManage, keyKill, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit)
	default:
		return renderHelpLine(c.width, keyEnterSend, keyTabNext, keyShiftTabPrev, keyCtrlKHome, keyEscBack, keyCtrlCQuit)
	}
}

func (c *chatScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	switch msg := msg.(type) {
	case modalResultMsg:
		return c, c.handleModalResult(msg)
	case tea.KeyMsg:
		if c.view == workspaceViewProcessLogs {
			if cmd, handled := c.handleProcessLogsKey(msg); handled {
				return c, cmd
			}
		}
		if handled := c.handleScrollableViewportKey(msg); handled {
			return c, nil
		}
		if cmd, handled := c.handleExplorerKey(msg); handled {
			return c, cmd
		}
		switch msg.String() {
		case "tab":
			c.advanceFocus(1)
			return c, nil
		case "shift+tab":
			c.advanceFocus(-1)
			return c, nil
		case "left", "h":
			if c.activeExplorerListFiltering() {
				break
			}
			if c.focus == chatFocusProcesses {
				c.setFocus(chatFocusChats)
				return c, nil
			}
			if c.focus == chatFocusExplorerList {
				c.setFocus(chatFocusProcesses)
				return c, nil
			}
			if c.focus == chatFocusExplorerDetail {
				c.setFocus(chatFocusExplorerList)
				return c, nil
			}
		case "right", "l":
			if c.activeExplorerListFiltering() {
				break
			}
			if c.focus == chatFocusChats {
				c.setFocus(chatFocusProcesses)
				return c, nil
			}
			if c.focus == chatFocusProcesses && c.activeExplorerSession() != nil {
				c.setFocus(chatFocusExplorerList)
				return c, nil
			}
			if c.focus == chatFocusExplorerList {
				if session := c.activeExplorerSession(); session != nil && session.Explorer != nil {
					if item, ok := session.Explorer.selectedNode(); ok {
						return c, c.openExplorerNodeDetail(session, item)
					}
				}
				c.setFocus(chatFocusExplorerDetail)
				return c, nil
			}
		case "m":
			if c.focus != chatFocusInput {
				return c, openModalCmd(c.newManageRootModal())
			}
		case "x":
			if c.focus != chatFocusInput {
				if cmd := c.newQuickActionModalCmd(); cmd != nil {
					return c, cmd
				}
				return c, nil
			}
		case "enter":
			if c.focus == chatFocusInput {
				if c.view != workspaceViewConversation {
					return c, nil
				}
				return c, c.submitMessage()
			}
			if c.focus == chatFocusExplorerList && !c.activeExplorerListFiltering() {
				return c, c.handleExplorerDefaultAction()
			}
			if c.focus == chatFocusChats || c.focus == chatFocusProcesses {
				c.handleSidebarEnter()
				return c, nil
			}
		}
	case spinner.TickMsg:
		if c.hasPendingSession() {
			var cmd tea.Cmd
			c.spinner, cmd = c.spinner.Update(msg)
			return c, cmd
		}
	case logTickMsg:
		var cmds []tea.Cmd
		refreshSession := c.explorerSessionForBackgroundRefresh()
		if c.pollInspectCompletionForExplorerRefresh() {
			if cmd := c.requestExplorerRefresh(refreshSession); cmd != nil {
				cmds = append(cmds, cmd)
			} else if refreshSession != nil {
				refreshSession.ExplorerRefreshQueued = refreshSession.Pending
			}
		}
		if refreshSession != nil && refreshSession.ExplorerRefreshQueued && !refreshSession.Pending {
			if cmd := c.requestExplorerRefresh(refreshSession); cmd != nil {
				cmds = append(cmds, cmd)
			} else {
				refreshSession.ExplorerRefreshQueued = false
			}
		}
		if c.view == workspaceViewProcessLogs || c.focus == chatFocusProcesses {
			c.syncProcessList()
		}
		if c.view == workspaceViewProcessLogs {
			c.refreshActiveProcess()
		}
		cmds = append(cmds, logTick())
		return c, tea.Batch(cmds...)
	case chatResponseMsg:
		return c, c.handleChatResponse(msg)
	case explorerResponseMsg:
		return c, c.handleExplorerResponse(msg)
	case chatWorkerEventMsg:
		return c, c.handleChatWorkerEvent(msg)
	case chatWorkerClosedMsg:
		return c, c.handleChatWorkerClosed(msg)
	case chatStreamTickMsg:
		return c, c.handleChatStreamTick()
	case processLogsCopiedMsg:
		c.handleProcessLogsCopied(msg)
		return c, nil
	case processActionResultMsg:
		return c, c.handleProcessActionResult(msg)
	}

	var cmds []tea.Cmd
	switch c.focus {
	case chatFocusInput:
		if c.view != workspaceViewConversation {
			break
		}
		var cmd tea.Cmd
		c.textarea, cmd = c.textarea.Update(msg)
		cmds = append(cmds, cmd)
		c.syncComposerForActiveSession()
	case chatFocusChats:
		var cmd tea.Cmd
		c.chatList, cmd = c.chatList.Update(msg)
		c.syncActiveFromList()
		cmds = append(cmds, cmd)
	case chatFocusProcesses:
		var cmd tea.Cmd
		c.procList, cmd = c.procList.Update(msg)
		c.syncActiveProcessFromList()
		cmds = append(cmds, cmd)
	case chatFocusViewport:
		if c.view == workspaceViewProcessLogs {
			var cmd tea.Cmd
			c.logView, cmd = c.logView.Update(msg)
			cmds = append(cmds, cmd)
		} else {
			session := c.store.activeSession()
			if session != nil && session.Kind != chatKindGraphExplorer {
				var cmd tea.Cmd
				session.Viewport, cmd = session.Viewport.Update(msg)
				cmds = append(cmds, cmd)
			}
		}
	case chatFocusExplorerList:
		session := c.activeExplorerSession()
		if session != nil && session.Explorer != nil {
			prevSelectionKey := selectedExplorerSelectionKey(session)
			var cmd tea.Cmd
			session.Explorer.list, cmd = session.Explorer.list.Update(msg)
			cmds = append(cmds, cmd)
			if nextSelectionKey := selectedExplorerSelectionKey(session); nextSelectionKey != prevSelectionKey {
				session.Explorer.refreshDetailFromSelection()
			}
			if nextSelectionKey := selectedExplorerNodeKey(session); nextSelectionKey != "" && nextSelectionKey != prevSelectionKey {
				cmds = append(cmds, c.maybeRequestSelectedExplorerNodeDetail(session))
			}
		}
	case chatFocusExplorerDetail:
		session := c.activeExplorerSession()
		if session != nil && session.Explorer != nil {
			var cmd tea.Cmd
			session.Explorer.detail, cmd = session.Explorer.detail.Update(msg)
			cmds = append(cmds, cmd)
		}
	}
	return c, tea.Batch(cmds...)
}

// activeExplorerSession returns the active explorer session when the workspace is in explorer mode.
func (c *chatScreen) activeExplorerSession() *chatSession {
	if c == nil || c.view != workspaceViewConversation || c.store == nil {
		return nil
	}
	session := c.store.activeSession()
	if session == nil || session.Kind != chatKindGraphExplorer || session.Explorer == nil {
		return nil
	}
	return session
}

// activeExplorerListFiltering reports whether the explorer row filter currently owns key events.
func (c *chatScreen) activeExplorerListFiltering() bool {
	if c == nil || c.focus != chatFocusExplorerList {
		return false
	}
	session := c.activeExplorerSession()
	if session == nil || session.Explorer == nil {
		return false
	}
	return session.Explorer.settingFilter()
}

// selectedExplorerNodeKey returns the cache identity for the active explorer row when it is a node.
func selectedExplorerNodeKey(session *chatSession) string {
	if session == nil || session.Explorer == nil {
		return ""
	}
	item, ok := session.Explorer.selectedNode()
	if !ok {
		return ""
	}
	return item.cacheKey()
}

// selectedExplorerSelectionKey returns the cache identity for the active explorer row, including artifacts.
func selectedExplorerSelectionKey(session *chatSession) string {
	if session == nil || session.Explorer == nil {
		return ""
	}
	if item, ok := session.Explorer.selectedNode(); ok {
		return item.cacheKey()
	}
	if item, ok := session.Explorer.selectedArtifact(); ok {
		return explorerArtifactSelectionKey(item)
	}
	return ""
}

// currentExplorerGraphTarget returns the anchored graph root when graph mode is active, otherwise the selected node.
func currentExplorerGraphTarget(session *chatSession) (graphExplorerNodeItem, bool) {
	if session == nil || session.Explorer == nil {
		return graphExplorerNodeItem{}, false
	}
	if item, ok := session.Explorer.graphRootNode(); ok {
		if explorerGraphEdgeForNode(item) != "" {
			return item, true
		}
	}
	return session.Explorer.selectedNode()
}

// currentExplorerGraphStructuralTarget prefers the selected graph frontier row for structural transitions and falls back to the anchored root.
func currentExplorerGraphStructuralTarget(session *chatSession) (graphExplorerNodeItem, bool) {
	if session == nil || session.Explorer == nil {
		return graphExplorerNodeItem{}, false
	}
	if item, ok := session.Explorer.selectedNode(); ok {
		return item, true
	}
	if item, ok := session.Explorer.graphRootNode(); ok {
		return item, true
	}
	return graphExplorerNodeItem{}, false
}

// explorerGraphEdgeForNode chooses the default dependency edge for one node type.
func explorerGraphEdgeForNode(item graphExplorerNodeItem) string {
	switch strings.TrimSpace(defaultExplorerValue(item.nodeType, item.blockKind)) {
	case explorerNodeTypeRepo:
		return ""
	case "package":
		return "code.depends_on_package"
	case "project":
		return ""
	default:
		return "code.depends_on"
	}
}

// explorerStructuralParentSelectionKey returns the row identity for the structural parent, when one exists.
func explorerStructuralParentSelectionKey(item graphExplorerNodeItem) (string, bool) {
	parentID := strings.TrimSpace(item.parentID)
	if parentID == "" && strings.TrimSpace(item.nodeType) == "project" {
		parentID = strings.TrimSpace(item.artifactRef)
	}
	if parentID == "" {
		return "", false
	}
	parent := graphExplorerNodeItem{
		graphRef:      strings.TrimSpace(item.graphRef),
		id:            parentID,
		artifactRef:   strings.TrimSpace(item.artifactRef),
		branch:        strings.TrimSpace(item.branch),
		snapshotStart: item.snapshotStart,
	}
	if parentID == strings.TrimSpace(item.artifactRef) {
		parent.nodeType = explorerNodeTypeRepo
		parent.snapshotStart = 0
	}
	return parent.cacheKey(), true
}

// requestExplorerStructuralParent reloads the closest structural parent frontier for one node.
func (c *chatScreen) requestExplorerStructuralParent(session *chatSession, item graphExplorerNodeItem) tea.Cmd {
	if c == nil || session == nil || session.Explorer == nil {
		return nil
	}
	nodeType := strings.TrimSpace(defaultExplorerValue(item.nodeType, item.blockKind))
	switch nodeType {
	case explorerNodeTypeRepo:
		return c.requestExplorerArtifacts(session)
	case "project":
		session.Explorer.setPreferredSelectionKey(explorerNodeCacheKey(
			strings.TrimSpace(item.graphRef),
			strings.TrimSpace(item.artifactRef),
			strings.TrimSpace(item.branch),
			strings.TrimSpace(item.artifactRef),
			0,
		))
		session.Explorer.lineageSnapshot = item.snapshotStart
		return c.requestExplorerOverview(session, explorerArtifactFromNode(item))
	default:
		parentSelectionKey, ok := explorerStructuralParentSelectionKey(item)
		if !ok {
			return nil
		}
		session.Explorer.setPreferredSelectionKey(parentSelectionKey)
		return tea.Batch(c.spinner.Tick, c.requestExplorerStructureNav(session, item, "inbound", true))
	}
}

// maybeRequestSelectedExplorerNodeDetail loads full detail for the currently selected explorer node when needed.
func (c *chatScreen) maybeRequestSelectedExplorerNodeDetail(session *chatSession) tea.Cmd {
	if c == nil || session == nil || session.Explorer == nil {
		return nil
	}
	item, ok := session.Explorer.selectedNode()
	if !ok {
		return nil
	}
	if session.Explorer.metadataRowSelected(item) {
		session.Explorer.refreshDetailFromSelection()
		return nil
	}
	if _, ok := session.Explorer.cachedNodeFull(item); ok {
		session.Explorer.refreshDetailFromSelection()
		return nil
	}
	return tea.Batch(c.spinner.Tick, c.requestExplorerNodeFullAuto(session, item))
}

// HandleBack clears transient explorer filter state before the app pops the workspace.
func (c *chatScreen) HandleBack() (tea.Cmd, bool) {
	if c == nil {
		return nil, false
	}
	session := c.activeExplorerSession()
	if session == nil || session.Explorer == nil {
		return nil, false
	}
	if session.Explorer.settingFilter() || strings.TrimSpace(session.Explorer.list.FilterValue()) != "" {
		updatedList, cmd := session.Explorer.list.Update(tea.KeyMsg{Type: tea.KeyEsc})
		session.Explorer.list = updatedList
		session.Explorer.refreshDetailFromSelection()
		return cmd, true
	}
	if session.Explorer.inGraphMode() {
		if session.Explorer.stepBackGraphMode() {
			c.setFocus(chatFocusExplorerList)
			return nil, true
		}
	}
	return nil, false
}

// syncComposerForActiveSession refreshes prompt styling from the active session kind.
func (c *chatScreen) syncComposerForActiveSession() {
	if c == nil || c.store == nil {
		return
	}
	c.normalizeFocusForActiveSession()
	c.syncComposerForSession(c.store.activeSession())
}

// syncComposerForSession updates the composer placeholder for the active workspace session.
func (c *chatScreen) syncComposerForSession(session *chatSession) {
	if c == nil {
		return
	}
	c.textarea.Placeholder = "Send a message..."
	if session == nil {
		return
	}
	if session.Kind == chatKindGraphExplorer && session.Explorer != nil {
		c.textarea.Placeholder = session.Explorer.inputPlaceholder()
	}
}

// normalizeFocusForActiveSession remaps explorer-only focus states when sessions change.
func (c *chatScreen) normalizeFocusForActiveSession() {
	if c == nil || c.store == nil || c.view != workspaceViewConversation {
		return
	}
	prev := c.focus
	session := c.store.activeSession()
	if session != nil && session.Kind == chatKindGraphExplorer && session.Explorer != nil {
		if c.focus == chatFocusViewport {
			c.focus = chatFocusExplorerList
		}
		if prev != c.focus {
			c.logDebug(
				"tui focus normalized for explorer session",
				"prev_focus", prev.String(),
				"next_focus", c.focus.String(),
				"session_id", strings.TrimSpace(session.ID),
				"session_kind", string(session.Kind),
			)
		}
		return
	}
	if c.focus == chatFocusExplorerList || c.focus == chatFocusExplorerDetail {
		c.focus = chatFocusViewport
	}
	if prev != c.focus {
		sessionID := ""
		sessionKind := ""
		if session != nil {
			sessionID = strings.TrimSpace(session.ID)
			sessionKind = string(session.Kind)
		}
		c.logDebug(
			"tui focus normalized for non-explorer session",
			"prev_focus", prev.String(),
			"next_focus", c.focus.String(),
			"session_id", sessionID,
			"session_kind", sessionKind,
		)
	}
}

// handleExplorerKey processes explorer-only shortcuts before generic workspace routing.
func (c *chatScreen) handleExplorerKey(msg tea.KeyMsg) (tea.Cmd, bool) {
	session := c.activeExplorerSession()
	if session == nil || session.Explorer == nil {
		return nil, false
	}
	if session.Pending {
		switch msg.String() {
		case "up", "down", "j", "k", "pgup", "pgdown", "b", "f", "u", "d", "g", "G", "home", "end":
			if c.focus == chatFocusExplorerList {
				return nil, applyListNavigationKey(&session.Explorer.list, msg)
			}
			if c.focus == chatFocusExplorerDetail {
				return nil, applyViewportScrollKey(&session.Explorer.detail, msg)
			}
		}
		return nil, false
	}
	if c.focus == chatFocusExplorerList && session.Explorer.settingFilter() {
		return nil, false
	}
	switch msg.String() {
	case "up", "down", "j", "k", "pgup", "pgdown", "b", "f", "u", "d", "g", "G", "home", "end":
		if c.focus == chatFocusExplorerList {
			prevSelectionKey := selectedExplorerSelectionKey(session)
			if !applyListNavigationKey(&session.Explorer.list, msg) {
				return nil, false
			}
			if nextSelectionKey := selectedExplorerSelectionKey(session); nextSelectionKey != prevSelectionKey {
				session.Explorer.refreshDetailFromSelection()
			}
			if nextSelectionKey := selectedExplorerNodeKey(session); nextSelectionKey != "" && nextSelectionKey != prevSelectionKey {
				return c.maybeRequestSelectedExplorerNodeDetail(session), true
			}
			return nil, true
		}
	}
	switch msg.String() {
	case "/":
		if c.focus == chatFocusInput {
			return nil, false
		}
		c.setFocus(chatFocusInput)
		return nil, true
	case "ctrl+o":
		return openModalCmd(c.newExplorerSettingsModal(session)), true
	case "a":
		if c.focus != chatFocusExplorerList && c.focus != chatFocusExplorerDetail {
			return nil, false
		}
		return openModalCmd(c.newExplorerActionsModal(session)), true
	case "]":
		if c.focus == chatFocusInput && strings.TrimSpace(c.textarea.Value()) != "" {
			return nil, false
		}
		if c.focus != chatFocusExplorerList && c.focus != chatFocusExplorerDetail && c.focus != chatFocusInput {
			return nil, false
		}
		if item, ok := session.Explorer.selectedArtifact(); ok {
			return c.requestExplorerOverview(session, item), true
		}
		item, ok := session.Explorer.selectedNode()
		if !ok {
			return nil, false
		}
		if session.Explorer.metadataRowSelected(item) && !session.Explorer.inGraphMode() {
			return nil, session.Explorer.descendRepoRoot()
		}
		if session.Explorer.inGraphMode() {
			item, ok = currentExplorerGraphStructuralTarget(session)
			if !ok {
				return nil, false
			}
			if !session.Explorer.canDescendStructureNode(item) {
				return nil, false
			}
			return tea.Batch(c.spinner.Tick, c.requestExplorerStructureNav(session, item, "outbound", false)), true
		}
		if !session.Explorer.canDescendStructureNode(item) {
			return nil, false
		}
		return tea.Batch(c.spinner.Tick, c.requestExplorerStructureNav(session, item, "outbound", false)), true
	case "[":
		if c.focus == chatFocusInput && strings.TrimSpace(c.textarea.Value()) != "" {
			return nil, false
		}
		if c.focus != chatFocusExplorerList && c.focus != chatFocusExplorerDetail && c.focus != chatFocusInput {
			return nil, false
		}
		if session.Explorer.inGraphMode() {
			item, ok := currentExplorerGraphStructuralTarget(session)
			if !ok {
				return nil, false
			}
			if cmd := c.requestExplorerStructuralParent(session, item); cmd != nil {
				return cmd, true
			}
			return nil, false
		}
		if session.Explorer.listMode == graphExplorerListStructure {
			if session.Explorer.stepBackListMode() {
				c.setFocus(chatFocusExplorerList)
				return nil, true
			}
			if item, ok := session.Explorer.selectedNode(); ok && !session.Explorer.metadataRowSelected(item) {
				metadataSelectionKey := explorerNodeCacheKey(
					strings.TrimSpace(item.graphRef),
					strings.TrimSpace(item.artifactRef),
					strings.TrimSpace(item.branch),
					strings.TrimSpace(item.artifactRef),
					0,
				)
				if session.Explorer.restoreSelection(metadataSelectionKey) {
					session.Explorer.refreshDetailFromSelection()
					c.setFocus(chatFocusExplorerList)
					return nil, true
				}
			}
			if item, ok := session.Explorer.selectedNode(); ok && session.Explorer.metadataRowSelected(item) {
				return c.requestExplorerArtifacts(session), true
			}
			if context := session.Explorer.structureContext; context != nil && session.Explorer.metadataRowSelected(*context) {
				session.Explorer.lineageSnapshot = 0
				return c.requestExplorerOverview(session, session.Explorer.structureRoot), true
			}
			return nil, false
		}
		if !session.Explorer.stepBackListMode() {
			return nil, false
		}
		c.setFocus(chatFocusExplorerList)
		return nil, true
	case "{", "}":
		if c.focus == chatFocusInput && strings.TrimSpace(c.textarea.Value()) != "" {
			return nil, false
		}
		if c.focus != chatFocusExplorerList && c.focus != chatFocusExplorerDetail && c.focus != chatFocusInput {
			return nil, false
		}
		item, ok := currentExplorerGraphTarget(session)
		if !ok {
			return nil, false
		}
		edge := explorerGraphEdgeForNode(item)
		if edge == "" {
			return nil, false
		}
		if msg.String() == "{" {
			session.Explorer.navDirection = "inbound"
		} else {
			session.Explorer.navDirection = "outbound"
		}
		session.Explorer.navEdge = edge
		return tea.Batch(c.spinner.Tick, c.requestExplorerNav(session, item)), true
	default:
		if c.focus == chatFocusExplorerList {
			return nil, applyListNavigationKey(&session.Explorer.list, msg)
		}
		return nil, false
	}
}

// handleScrollableViewportKey applies shared vi-style scrolling shortcuts to chat, explorer detail, and process log panes.
func (c *chatScreen) handleScrollableViewportKey(msg tea.KeyMsg) bool {
	if c == nil {
		return false
	}
	if c.view == workspaceViewProcessLogs && c.focus == chatFocusViewport && !c.logsFilterActive {
		return applyViewportScrollKey(&c.logView, msg)
	}
	if c.view == workspaceViewConversation && c.focus == chatFocusViewport {
		if c.store == nil {
			return false
		}
		session := c.store.activeSession()
		if session != nil && session.Kind != chatKindGraphExplorer {
			return applyViewportScrollKey(&session.Viewport, msg)
		}
	}
	if c.focus != chatFocusExplorerDetail {
		return false
	}
	session := c.activeExplorerSession()
	if session == nil || session.Explorer == nil {
		return false
	}
	return applyViewportScrollKey(&session.Explorer.detail, msg)
}

// applyListNavigationKey applies one shared vi-style navigation shortcut to the supplied list model.
func applyListNavigationKey(model *list.Model, msg tea.KeyMsg) bool {
	if model == nil {
		return false
	}
	items := model.Items()
	if len(items) == 0 {
		return false
	}
	index := model.Index()
	maxIndex := len(items) - 1
	pageSize := model.Height() - 1
	if pageSize < 1 {
		pageSize = 1
	}
	halfPage := pageSize / 2
	if halfPage < 1 {
		halfPage = 1
	}
	switch msg.String() {
	case "up", "k":
		index--
	case "down", "j":
		index++
	case "pgup", "b":
		index -= pageSize
	case "pgdown", "f":
		index += pageSize
	case "u":
		index -= halfPage
	case "d":
		index += halfPage
	case "g", "home":
		index = 0
	case "G", "end":
		index = maxIndex
	default:
		return false
	}
	if index < 0 {
		index = 0
	}
	if index > maxIndex {
		index = maxIndex
	}
	direction := 1
	switch msg.String() {
	case "up", "k", "pgup", "b", "u":
		direction = -1
	}
	index = graphExplorerSelectableIndex(items, index, direction)
	if index < 0 {
		return false
	}
	model.Select(index)
	return true
}

// applyViewportScrollKey applies one shared scroll shortcut to the supplied viewport.
func applyViewportScrollKey(view *viewport.Model, msg tea.KeyMsg) bool {
	if view == nil {
		return false
	}
	switch msg.String() {
	case "up", "k":
		view.ScrollUp(1)
	case "down", "j":
		view.ScrollDown(1)
	case "pgup", "b":
		view.PageUp()
	case "pgdown", "f":
		view.PageDown()
	case "u":
		view.HalfPageUp()
	case "d":
		view.HalfPageDown()
	case "g", "home":
		view.GotoTop()
	case "G", "end":
		view.GotoBottom()
	default:
		return false
	}
	return true
}

// handleExplorerDefaultAction opens the most likely drill-down for the selected explorer row.
func (c *chatScreen) handleExplorerDefaultAction() tea.Cmd {
	session := c.activeExplorerSession()
	if session == nil || session.Explorer == nil {
		return nil
	}
	if session.Pending {
		return nil
	}
	explorer := session.Explorer
	switch explorer.listMode {
	case graphExplorerListArtifacts:
		item, ok := explorer.selectedArtifact()
		if !ok {
			return nil
		}
		return c.requestExplorerOverview(session, item)
	default:
		item, ok := explorer.selectedNode()
		if !ok {
			return nil
		}
		return c.openExplorerNodeDetail(session, item)
	}
}

// openExplorerNodeDetail focuses the inspector and loads one full node payload when the cache is cold.
func (c *chatScreen) openExplorerNodeDetail(session *chatSession, item graphExplorerNodeItem) tea.Cmd {
	if c == nil || session == nil || session.Explorer == nil {
		return nil
	}
	c.setFocus(chatFocusExplorerDetail)
	if session.Explorer.metadataRowSelected(item) {
		session.Explorer.refreshDetailFromSelection()
		c.ensureViewportForSession(session)
		return nil
	}
	if _, ok := session.Explorer.cachedNodeFull(item); ok {
		session.Explorer.refreshDetailFromSelection()
		c.ensureViewportForSession(session)
		return nil
	}
	return tea.Batch(c.spinner.Tick, c.requestExplorerNodeFull(session, item))
}

// handleProcessLogsKey processes logs-mode filtering and copy shortcuts.
func (c *chatScreen) handleProcessLogsKey(msg tea.KeyMsg) (tea.Cmd, bool) {
	if c == nil {
		return nil, false
	}
	if msg.String() == "ctrl+o" {
		c.beginProcessLogFilterModal()
		return openModalCmd(c.newProcessLogFilterSettingsModal()), true
	}
	switch msg.String() {
	case "/":
		if !c.logsFilterActive {
			c.logsFilterActive = true
			c.logsFilterInput.Focus()
			c.logsCopyStatus = ""
			return nil, true
		}
	case "ctrl+y":
		return c.copyFilteredLogsCmd(), true
	}
	if !c.logsFilterActive {
		return nil, false
	}
	switch msg.String() {
	case "enter":
		c.logsFilterActive = false
		c.logsFilterInput.Blur()
		return nil, true
	case "tab", "shift+tab":
		c.logsFilterActive = false
		c.logsFilterInput.Blur()
		return nil, false
	}
	var cmd tea.Cmd
	c.logsFilterInput, cmd = c.logsFilterInput.Update(msg)
	c.logsCopyStatus = ""
	c.applyProcessLogFilter(c.logView.AtBottom())
	return cmd, true
}

// copyFilteredLogsCmd copies the currently filtered in-memory logs to the clipboard.
func (c *chatScreen) copyFilteredLogsCmd() tea.Cmd {
	if c == nil {
		return nil
	}
	text := stripProcessLogCopyText(c.filteredProcessLogText)
	lines := c.filteredProcessLogLines
	copyFn := c.copyLogsFn
	if copyFn == nil {
		copyFn = copyTextToClipboard
	}
	return func() tea.Msg {
		if strings.TrimSpace(text) == "" || lines == 0 {
			return processLogsCopiedMsg{Err: fmt.Errorf("no filtered logs to copy")}
		}
		return processLogsCopiedMsg{CopiedLines: lines, Err: copyFn(text)}
	}
}

// stripProcessLogCopyText removes ANSI control sequences before clipboard copy.
func stripProcessLogCopyText(text string) string {
	return ansi.Strip(text)
}

// handleProcessLogsCopied stores user-facing copy feedback for logs mode.
func (c *chatScreen) handleProcessLogsCopied(msg processLogsCopiedMsg) {
	if c == nil {
		return
	}
	if msg.Err != nil {
		c.logsCopyStatus = "Copy failed: " + strings.TrimSpace(msg.Err.Error())
		return
	}
	c.logsCopyStatus = fmt.Sprintf("Copied %d lines", msg.CopiedLines)
}

func (c *chatScreen) View() string {
	sidebar := c.renderSidebar()
	main := c.renderMain()
	return lipgloss.JoinHorizontal(lipgloss.Top, sidebar, " ", main)
}

func (c *chatScreen) renderSidebar() string {
	if c.sidebarW == 0 {
		c.sidebarW = clampSidebarWidth(c.width)
		c.resizeLists()
	}
	chatOuter, procOuter := c.sidebarPaneOuterHeights(c.sidebarHeight())
	sidebarInnerWidth := c.sidebarInnerWidth()
	_, frameHeight := chatPaneFrameSize()

	chatInnerHeight := chatOuter - frameHeight
	if chatInnerHeight < 1 {
		chatInnerHeight = 1
	}
	procInnerHeight := procOuter - frameHeight
	if procInnerHeight < 1 {
		procInnerHeight = 1
	}

	chatContent := lipgloss.NewStyle().
		Width(sidebarInnerWidth).
		MaxWidth(sidebarInnerWidth).
		Height(chatInnerHeight).
		MaxHeight(chatInnerHeight).
		Render(strings.TrimRight(c.chatList.View(), "\n"))
	procContent := lipgloss.NewStyle().
		Width(sidebarInnerWidth).
		MaxWidth(sidebarInnerWidth).
		Height(procInnerHeight).
		MaxHeight(procInnerHeight).
		Render(strings.TrimRight(c.procList.View(), "\n"))

	chats := paneFrameStyle(c.focus == chatFocusChats).Render(chatContent)
	processes := paneFrameStyle(c.focus == chatFocusProcesses).Render(procContent)
	c.logSidebarLayout(sidebarInnerWidth, chatOuter, procOuter)
	return lipgloss.JoinVertical(lipgloss.Left, chats, processes)
}

// renderMain renders the active main viewport mode.
func (c *chatScreen) renderMain() string {
	if c.view == workspaceViewProcessLogs {
		return c.renderProcessLogs()
	}
	return c.renderConversation(c.store.activeSession())
}

// renderConversation renders the active workspace session and composer.
func (c *chatScreen) renderConversation(session *chatSession) string {
	if session != nil && session.Kind == chatKindGraphExplorer && session.Explorer != nil {
		return c.renderExplorer(session)
	}
	return c.renderChat(session)
}

// renderChat renders the active conversation viewport and composer.
func (c *chatScreen) renderChat(session *chatSession) string {
	bodyHeight := c.chatBodyInnerHeight()
	inputHeight := c.mainFooterInnerHeight()
	inputContent := lipgloss.NewStyle().
		Width(c.chatInnerWidth()).
		Height(inputHeight).
		Render(strings.TrimRight(c.textarea.View(), "\n"))
	if session == nil {
		body := lipgloss.NewStyle().
			Width(c.chatInnerWidth()).
			Height(bodyHeight).
			Render("No chats yet. Open Home (ctrl+k) to start a chat.")
		bodyPanel := paneFrameStyle(c.focus == chatFocusViewport).Render(body)
		inputPanel := paneFrameStyle(c.focus == chatFocusInput).Render(inputContent)
		return lipgloss.JoinVertical(lipgloss.Left, bodyPanel, inputPanel)
	}
	body := session.Viewport.View()
	status := c.pendingStatusLabel(session)
	parts := []string{body}
	if session.Pending && !session.PendingProgressLive && len(session.PendingSteps) > 0 {
		parts = append(parts, "", hintStyle().Render(strings.Join(session.PendingSteps, "\n")))
	}
	if status != "" {
		parts = append(parts, "", hintStyle().Render(status))
	}
	bodyContent := lipgloss.NewStyle().
		Width(c.chatInnerWidth()).
		Height(bodyHeight).
		Render(strings.Join(parts, "\n"))
	bodyPanel := paneFrameStyle(c.focus == chatFocusViewport).Render(bodyContent)
	inputPanel := paneFrameStyle(c.focus == chatFocusInput).Render(inputContent)
	return lipgloss.JoinVertical(lipgloss.Left, bodyPanel, inputPanel)
}

// renderExplorer renders the graph explorer split view and phrase-only footer composer.
func (c *chatScreen) renderExplorer(session *chatSession) string {
	bodyHeight := c.chatBodyInnerHeight()
	inputHeight := c.mainFooterInnerHeight()
	explorer := session.Explorer
	if explorer == nil {
		return c.renderChat(session)
	}
	body := explorer.View(c.focus == chatFocusExplorerList, c.focus == chatFocusExplorerDetail)
	bodyContent := lipgloss.NewStyle().
		Width(c.chatInnerWidth()).
		Height(bodyHeight).
		Render(body)
	bodyPanel := paneFrameStyle(c.focus == chatFocusExplorerList || c.focus == chatFocusExplorerDetail).Render(bodyContent)
	footerLines := []string{strings.TrimRight(c.textarea.View(), "\n")}
	status := explorer.footerStatus()
	if pending := c.pendingStatusLabel(session); pending != "" {
		status = strings.TrimSpace(strings.Join([]string{status, pending}, "  •  "))
	}
	if strings.TrimSpace(status) != "" {
		footerLines = append(footerLines, hintStyle().Render(c.normalizeLogsFooterLine(status)))
	}
	inputContent := lipgloss.NewStyle().
		Width(c.chatInnerWidth()).
		Height(inputHeight).
		Render(strings.Join(footerLines, "\n"))
	inputPanel := paneFrameStyle(c.focus == chatFocusInput).Render(inputContent)
	return lipgloss.JoinVertical(lipgloss.Left, bodyPanel, inputPanel)
}

// renderProcessLogs renders log output for the selected process.
func (c *chatScreen) renderProcessLogs() string {
	bodyHeight := c.chatBodyInnerHeight()
	header := "Process logs"
	if title := strings.TrimSpace(c.activeProcessTitle); title != "" {
		header = title
	} else if strings.TrimSpace(c.activeProcessID) != "" {
		header = fmt.Sprintf("%s (%s)", c.activeProcessID, strings.TrimSpace(c.activeProcessKind))
	}
	dividerWidth := len(strings.TrimSpace(header))
	if dividerWidth < 18 {
		dividerWidth = 18
	}
	body := fmt.Sprintf(
		"%s\n%s\n%s",
		titleStyle().Render(header),
		dividerStyle().Render(strings.Repeat("─", dividerWidth)),
		c.logView.View(),
	)
	bodyContent := lipgloss.NewStyle().Width(c.chatInnerWidth()).Height(bodyHeight).Render(body)
	bodyPanel := paneFrameStyle(c.focus == chatFocusViewport).Render(bodyContent)
	footer := c.renderProcessLogsFooter()
	inputPanel := paneFrameStyle(c.logsFilterActive).Render(footer)
	return lipgloss.JoinVertical(lipgloss.Left, bodyPanel, inputPanel)
}

// renderProcessLogsFooter renders the logs filter input and status line.
func (c *chatScreen) renderProcessLogsFooter() string {
	if c == nil {
		return ""
	}
	filterLine := strings.TrimRight(c.logsFilterInput.View(), "\n")
	if strings.TrimSpace(filterLine) == "" {
		filterLine = "Filter logs: "
	}
	statusLine := hintStyle().Render(c.processLogsStatusText())
	content := strings.Join([]string{filterLine, statusLine}, "\n")
	return lipgloss.NewStyle().
		Width(c.chatInnerWidth()).
		Height(c.mainFooterInnerHeight()).
		Render(content)
}

// processLogsStatusText returns one concise status line for logs mode.
func (c *chatScreen) processLogsStatusText() string {
	if c == nil {
		return ""
	}
	countText := fmt.Sprintf("showing %d/%d", c.filteredProcessLogLines, c.totalProcessLogLines)
	if strings.TrimSpace(c.logsFilterInput.Value()) == "" && c.logsLevelFilters.enabledCount() == 6 {
		countText = fmt.Sprintf("lines %d", c.totalProcessLogLines)
	}
	parts := []string{
		countText,
		"view " + c.logsDisplayMode.String(),
		"/ filter",
		"match " + c.logsMatchMode.String(),
		fmt.Sprintf("lvls %d/6", c.logsLevelFilters.enabledCount()),
	}
	if logFilePath := strings.TrimSpace(c.activeProcessLogFile); logFilePath != "" {
		parts = append(parts, "file "+shortCompactPathValue(logFilePath, 40))
	}
	if strings.TrimSpace(c.logsCopyStatus) != "" {
		parts = append(parts, strings.TrimSpace(c.logsCopyStatus))
	}
	return c.normalizeLogsFooterLine(strings.Join(parts, "  •  "))
}

// clampSidebarWidth computes a readable sidebar width for the given terminal width.
func clampSidebarWidth(total int) int {
	if total <= 0 {
		return 26
	}
	width := total / 3
	if width < 24 {
		width = 24
	}
	if width > 32 {
		width = 32
	}
	return width
}

// chatWidth returns the available width for the chat pane.
func (c *chatScreen) chatWidth() int {
	frameWidth, _ := chatPaneFrameSize()
	if c.sidebarW == 0 {
		c.sidebarW = clampSidebarWidth(c.width)
	}
	width := c.width - c.sidebarW - 1
	minWidth := 20 + frameWidth
	if width < minWidth {
		width = minWidth
	}
	return width
}

// chatInnerWidth returns the content width inside bordered chat panes.
func (c *chatScreen) chatInnerWidth() int {
	frameWidth, _ := chatPaneFrameSize()
	width := c.chatWidth() - frameWidth
	if width < 20 {
		width = 20
	}
	return width
}

// sidebarInnerWidth returns the content width inside sidebar panes.
func (c *chatScreen) sidebarInnerWidth() int {
	frameWidth, _ := chatPaneFrameSize()
	width := c.sidebarW - frameWidth
	if width < 12 {
		width = 12
	}
	return width
}

// sidebarHeight returns the available sidebar height.
func (c *chatScreen) sidebarHeight() int {
	total := c.height
	if total < 2 {
		total = 2
	}
	return total
}

// sidebarPaneOuterHeights splits sidebar height into chat/process pane outer heights.
func (c *chatScreen) sidebarPaneOuterHeights(total int) (int, int) {
	_, frameHeight := chatPaneFrameSize()
	minOuter := frameHeight + 1
	if total < minOuter*2 {
		chatOuter := total / 2
		procOuter := total - chatOuter
		if chatOuter < frameHeight {
			chatOuter = frameHeight
		}
		if procOuter < frameHeight {
			procOuter = frameHeight
		}
		for chatOuter+procOuter > total {
			if chatOuter > frameHeight {
				chatOuter--
				continue
			}
			if procOuter > frameHeight {
				procOuter--
				continue
			}
			break
		}
		sum := chatOuter + procOuter
		if sum < total {
			chatOuter += total - sum
		}
		return chatOuter, procOuter
	}
	chatOuter := (total * 2) / 3
	procOuter := total - chatOuter
	if chatOuter < minOuter {
		chatOuter = minOuter
	}
	if procOuter < minOuter {
		procOuter = minOuter
	}
	sum := chatOuter + procOuter
	if sum > total {
		overflow := sum - total
		reducibleChat := chatOuter - minOuter
		if reducibleChat > 0 {
			reduce := overflow
			if reduce > reducibleChat {
				reduce = reducibleChat
			}
			chatOuter -= reduce
			overflow -= reduce
		}
		if overflow > 0 {
			reducibleProc := procOuter - minOuter
			if reducibleProc > 0 {
				reduce := overflow
				if reduce > reducibleProc {
					reduce = reducibleProc
				}
				procOuter -= reduce
			}
		}
	} else if sum < total {
		chatOuter += total - sum
	}
	return chatOuter, procOuter
}

// resizeLists applies the current width/height layout to sidebar lists.
func (c *chatScreen) resizeLists() {
	if c.sidebarW == 0 {
		c.sidebarW = clampSidebarWidth(c.width)
	}
	totalHeight := c.sidebarHeight()
	_, frameHeight := chatPaneFrameSize()
	chatOuter, procOuter := c.sidebarPaneOuterHeights(totalHeight)
	sidebarInnerWidth := c.sidebarInnerWidth()
	chatInnerHeight := chatOuter - frameHeight
	if chatInnerHeight < 1 {
		chatInnerHeight = 1
	}
	procInnerHeight := procOuter - frameHeight
	if procInnerHeight < 1 {
		procInnerHeight = 1
	}
	c.chatList.SetSize(sidebarInnerWidth, chatInnerHeight)
	c.procList.SetSize(sidebarInnerWidth, procInnerHeight)
}

// advanceFocus moves focus forward or backward across chat panes.
func (c *chatScreen) advanceFocus(delta int) {
	order := []chatFocus{chatFocusChats, chatFocusProcesses, chatFocusViewport}
	if c.view == workspaceViewConversation {
		if c.activeExplorerSession() != nil {
			order = []chatFocus{chatFocusChats, chatFocusProcesses, chatFocusExplorerList, chatFocusExplorerDetail, chatFocusInput}
		} else {
			order = append(order, chatFocusInput)
		}
	}
	index := 0
	for i, focus := range order {
		if focus == c.focus {
			index = i
			break
		}
	}
	index = (index + delta + len(order)) % len(order)
	c.setFocus(order[index])
}

// setFocus updates the active focus and input state.
func (c *chatScreen) setFocus(next chatFocus) {
	prev := c.focus
	if next == chatFocusInput && c.view != workspaceViewConversation {
		next = chatFocusViewport
	}
	if c.activeExplorerSession() == nil {
		if next == chatFocusExplorerList || next == chatFocusExplorerDetail {
			next = chatFocusViewport
		}
	} else if next == chatFocusViewport {
		next = chatFocusExplorerList
	}
	c.focus = next
	if prev != next {
		sessionID := ""
		sessionKind := ""
		if c.store != nil {
			if session := c.store.activeSession(); session != nil {
				sessionID = strings.TrimSpace(session.ID)
				sessionKind = string(session.Kind)
			}
		}
		c.logDebug(
			"tui focus changed",
			"prev_focus", prev.String(),
			"next_focus", next.String(),
			"view", c.view.String(),
			"session_id", sessionID,
			"session_kind", sessionKind,
		)
	}
	if next == chatFocusInput {
		c.textarea.Focus()
		c.syncComposerForActiveSession()
		return
	}
	c.textarea.Blur()
}

// syncLists refreshes sidebar chat and process lists.
func (c *chatScreen) syncLists() {
	c.syncChatList()
	c.syncProcessList()
}

// syncChatList rebuilds the chat list items from the store.
func (c *chatScreen) syncChatList() {
	var items []list.Item
	if c.store != nil {
		if c.store.activeSession() == nil && len(c.store.sessions) > 0 {
			c.store.active = 0
		}
		for _, session := range c.store.sessions {
			label := session.Title
			if strings.TrimSpace(label) == "" {
				label = session.ID
			}
			if session.Pending {
				label = fmt.Sprintf("%s (waiting)", label)
			}
			items = append(items, chatListItem{id: session.ID, title: label})
		}
	}
	c.chatList.SetItems(items)
	c.syncListSelection()
}

// syncProcessList rebuilds the process list from active service state.
func (c *chatScreen) syncProcessList() {
	var items []list.Item
	preserveKind := strings.TrimSpace(c.activeProcessKind)
	preserveID := strings.TrimSpace(c.activeProcessID)
	if preserveKind == "" || preserveID == "" {
		if selected, ok := c.procList.SelectedItem().(processListItem); ok {
			preserveKind = strings.TrimSpace(selected.kind)
			preserveID = strings.TrimSpace(selected.id)
		}
	}
	if c.service == nil {
		items = append(items, processListItem{title: "Unavailable", kind: "none", id: ""})
	} else {
		for _, instance := range c.service.MCPInstances() {
			label := fmt.Sprintf("MCP %s", instance.ID)
			if instance.Status != "" {
				label = fmt.Sprintf("%s (%s)", label, instance.Status)
			}
			items = append(items, processListItem{
				kind:        "mcp",
				id:          strings.TrimSpace(instance.ID),
				title:       label,
				status:      strings.TrimSpace(instance.Status),
				logFilePath: strings.TrimSpace(instance.LogFilePath),
				logs:        instance.Logs,
			})
		}
		for _, instance := range c.service.InspectInstances() {
			label := strings.TrimSpace(instance.Title)
			if label == "" {
				label = fmt.Sprintf("Ingest %s", instance.ID)
			}
			if instance.Status != "" {
				label = fmt.Sprintf("%s (%s)", label, instance.Status)
			}
			items = append(items, processListItem{
				kind:        "ingest",
				id:          strings.TrimSpace(instance.ID),
				title:       label,
				status:      strings.TrimSpace(instance.Status),
				logFilePath: strings.TrimSpace(instance.LogFilePath),
				logs:        instance.Logs,
			})
		}
	}
	if len(items) == 0 {
		items = append(items, processListItem{title: "No running jobs", kind: "none", id: ""})
	}
	if processListMatchesItems(c.procList.Items(), items) {
		c.syncActiveProcessFromList()
		return
	}
	c.procList.SetItems(items)
	selected := false
	if preserveKind != "" && preserveID != "" {
		for index, item := range c.procList.Items() {
			process, ok := item.(processListItem)
			if !ok {
				continue
			}
			if strings.TrimSpace(process.kind) != preserveKind || strings.TrimSpace(process.id) != preserveID {
				continue
			}
			c.procList.Select(index)
			selected = true
			break
		}
	}
	if !selected && len(items) > 0 {
		c.procList.Select(0)
	}
	c.syncActiveProcessFromList()
}

// processListMatchesItems reports whether the current process rows already match one rebuilt process dataset.
func processListMatchesItems(current []list.Item, next []list.Item) bool {
	if len(current) != len(next) {
		return false
	}
	for index := range current {
		currentItem, ok := current[index].(processListItem)
		if !ok {
			return false
		}
		nextItem, ok := next[index].(processListItem)
		if !ok {
			return false
		}
		if !sameProcessListItem(currentItem, nextItem) {
			return false
		}
	}
	return true
}

// sameProcessListItem reports whether two process sidebar rows are equivalent for list-refresh purposes.
func sameProcessListItem(left processListItem, right processListItem) bool {
	return strings.TrimSpace(left.kind) == strings.TrimSpace(right.kind) &&
		strings.TrimSpace(left.id) == strings.TrimSpace(right.id) &&
		strings.TrimSpace(left.title) == strings.TrimSpace(right.title) &&
		strings.TrimSpace(left.status) == strings.TrimSpace(right.status) &&
		strings.TrimSpace(left.logFilePath) == strings.TrimSpace(right.logFilePath) &&
		sameProcessLogBuffer(left.logs, right.logs)
}

// sameProcessLogBuffer reports whether two process-log buffers refer to the same underlying live stream.
func sameProcessLogBuffer(left LogBuffer, right LogBuffer) bool {
	if left == nil || right == nil {
		return left == right
	}
	leftValue := reflect.ValueOf(left)
	rightValue := reflect.ValueOf(right)
	if !leftValue.IsValid() || !rightValue.IsValid() {
		return !leftValue.IsValid() && !rightValue.IsValid()
	}
	if leftValue.Type() != rightValue.Type() {
		return false
	}
	if leftValue.Type().Comparable() {
		return left == right
	}
	switch leftValue.Kind() {
	case reflect.Ptr, reflect.UnsafePointer, reflect.Map, reflect.Slice, reflect.Func, reflect.Chan:
		return leftValue.Pointer() == rightValue.Pointer()
	default:
		return false
	}
}

// syncActiveFromList updates the active chat based on the list selection.
func (c *chatScreen) syncActiveFromList() {
	item, ok := c.chatList.SelectedItem().(chatListItem)
	if !ok {
		return
	}
	if c.store == nil {
		return
	}
	if session := c.store.activeSession(); session != nil && session.ID == item.id {
		return
	}
	c.store.setActiveByID(item.id)
	c.syncComposerForActiveSession()
	c.ensureViewport()
}

// syncActiveProcessFromList updates selected process metadata from the process list selection.
func (c *chatScreen) syncActiveProcessFromList() {
	item, ok := c.procList.SelectedItem().(processListItem)
	if !ok {
		c.resetProcessLogsState()
		return
	}
	kind := strings.TrimSpace(item.kind)
	id := strings.TrimSpace(item.id)
	if id == "" {
		c.resetProcessLogsState()
		return
	}
	selectionChanged := c.activeProcessKind != kind || c.activeProcessID != id
	c.activeProcessKind = kind
	c.activeProcessID = id
	c.activeProcessTitle = strings.TrimSpace(item.title)
	c.activeProcessLogFile = strings.TrimSpace(item.logFilePath)
	c.activeProcessLogs = item.logs
	if c.width > 0 && c.height > 0 && c.view == workspaceViewProcessLogs {
		c.resizeLogsFilterInput()
		if c.logView.Width != c.chatInnerWidth() || c.logView.Height != c.processLogBodyHeight() {
			c.resizeLogViewport()
		}
	}
	if selectionChanged && c.activeProcessLogs != nil {
		// Reload from the selected process snapshot immediately; the new buffer may
		// have historical lines but no recent change signal.
		c.rawProcessLogLines = splitProcessLogLines(c.activeProcessLogs.String())
		if c.view == workspaceViewProcessLogs {
			c.applyProcessLogFilter(true)
			return
		}
	}
	if c.view == workspaceViewProcessLogs {
		c.refreshActiveProcess()
	}
}

// processLogBodyHeight returns the current process-log viewport body height for the active workspace size.
func (c *chatScreen) processLogBodyHeight() int {
	if c == nil {
		return 3
	}
	_, frameHeight := chatPaneFrameSize()
	height := c.chatBodyInnerHeight() - frameHeight
	if height < 3 {
		height = 3
	}
	return height
}

// syncListSelection aligns the list cursor with the active chat session.
func (c *chatScreen) syncListSelection() {
	if c.store == nil {
		return
	}
	active := c.store.activeSession()
	if active == nil {
		return
	}
	for idx, item := range c.chatList.Items() {
		chatItem, ok := item.(chatListItem)
		if !ok {
			continue
		}
		if chatItem.id == active.ID {
			c.chatList.Select(idx)
			return
		}
	}
}

// handleSidebarEnter selects the focused sidebar item and routes the main view.
func (c *chatScreen) handleSidebarEnter() {
	if c.focus == chatFocusProcesses {
		c.view = workspaceViewProcessLogs
		c.syncActiveProcessFromList()
		if c.width > 0 && c.height > 0 {
			c.resizeLogsFilterInput()
			c.resizeLogViewport()
		}
		c.refreshActiveProcess()
		c.setFocus(chatFocusViewport)
		return
	}
	if c.focus != chatFocusChats {
		return
	}
	c.syncActiveFromList()
	c.activateConversation()
}

func (c *chatScreen) ensureViewport() {
	if c == nil || c.store == nil {
		return
	}
	c.ensureViewportForSession(c.store.activeSession())
}

// ensureViewportForSession recalculates viewport dimensions for one chat session.
func (c *chatScreen) ensureViewportForSession(session *chatSession) {
	if c == nil || session == nil {
		return
	}
	if session.Kind == chatKindGraphExplorer && session.Explorer != nil {
		width := c.chatInnerWidth()
		height := c.chatBodyInnerHeight()
		if session.Explorer.width != width || session.Explorer.height != height {
			session.Explorer.SetSize(width, height)
		}
		c.logExplorerLayout("ensure-viewport", session, "")
		return
	}
	if session.Viewport.Width == 0 {
		session.Viewport = viewport.New(0, 0)
	}
	availableWidth := c.chatInnerWidth()
	availableHeight := c.chatBodyInnerHeight() - c.pendingMetaLines(session)
	if availableHeight < 3 {
		availableHeight = 3
	}
	session.Viewport.Width = availableWidth
	session.Viewport.Height = availableHeight
	session.Viewport.MouseWheelEnabled = true
	session.Viewport.MouseWheelDelta = 3
	if session.LastRender != availableWidth {
		session.LastRender = availableWidth
	}
	c.logDebug(
		"tui chat viewport resized",
		"session_id", strings.TrimSpace(session.ID),
		"session_kind", string(session.Kind),
		"width", session.Viewport.Width,
		"height", session.Viewport.Height,
		"pending_meta_lines", c.pendingMetaLines(session),
	)
}

// resizeLogViewport applies layout constraints to the process log viewport.
func (c *chatScreen) resizeLogViewport() {
	if c == nil {
		return
	}
	atBottom := c.logView.AtBottom()
	width := c.chatInnerWidth()
	height := c.processLogBodyHeight()
	if c.logView.Width == width && c.logView.Height == height {
		c.logView.MouseWheelEnabled = true
		c.logView.MouseWheelDelta = 3
		return
	}
	c.logView.Width = width
	c.logView.Height = height
	c.logView.MouseWheelEnabled = true
	c.logView.MouseWheelDelta = 3
	c.logDebug(
		"tui process log viewport resized",
		"active_process_kind", strings.TrimSpace(c.activeProcessKind),
		"active_process_id", strings.TrimSpace(c.activeProcessID),
		"width", c.logView.Width,
		"height", c.logView.Height,
		"offset", c.logView.YOffset,
		"at_bottom", c.logView.AtBottom(),
	)
	if len(c.rawProcessLogLines) > 0 {
		c.applyProcessLogFilter(atBottom)
	}
}

// resizeLogsFilterInput applies logs footer input width constraints.
func (c *chatScreen) resizeLogsFilterInput() {
	if c == nil {
		return
	}
	promptWidth := lipgloss.Width(c.logsFilterInput.Prompt)
	width := c.chatInnerWidth() - promptWidth - 1
	if width < 8 {
		width = 8
	}
	c.logsFilterInput.Width = width
}

// refreshActiveProcess updates process log content while preserving scroll position.
func (c *chatScreen) refreshActiveProcess() {
	if c == nil {
		return
	}
	if c.activeProcessLogs == nil {
		c.resetProcessLogsState()
		return
	}
	atBottom := c.logView.AtBottom()
	if c.activeProcessLogs.ConsumeChanged() {
		c.rawProcessLogLines = splitProcessLogLines(c.activeProcessLogs.String())
		c.applyProcessLogFilter(atBottom)
		return
	}
	if len(c.rawProcessLogLines) == 0 && strings.TrimSpace(c.logView.View()) == "" {
		c.rawProcessLogLines = splitProcessLogLines(c.activeProcessLogs.String())
		c.applyProcessLogFilter(true)
	}
}

// splitProcessLogLines normalizes and splits one in-memory process log snapshot into lines.
func splitProcessLogLines(content string) []string {
	content = strings.ReplaceAll(content, "\r\n", "\n")
	if content == "" {
		return nil
	}
	lines := strings.Split(content, "\n")
	if len(lines) > 0 && lines[len(lines)-1] == "" {
		lines = lines[:len(lines)-1]
	}
	return lines
}

// compactProcessLogLines rewrites raw log lines into compact viewport-friendly summaries.
func compactProcessLogLines(lines []string) []string {
	if len(lines) == 0 {
		return nil
	}
	compacted := make([]string, 0, len(lines))
	for _, line := range lines {
		compacted = append(compacted, compactProcessLogLine(line))
	}
	return compacted
}

// compactProcessLogLine moves counts and identity fields earlier so they survive viewport truncation.
func compactProcessLogLine(line string) string {
	entry, ok := parseCompactProcessLogLine(line)
	if !ok {
		return strings.TrimSpace(line)
	}
	return renderCompactProcessLogEntry(entry)
}

// parseCompactProcessLogLine parses one raw log line into compact semantic pieces.
func parseCompactProcessLogLine(line string) (compactProcessLogEntry, bool) {
	clean := strings.TrimSpace(ansi.Strip(line))
	if clean == "" {
		return compactProcessLogEntry{}, false
	}
	matches := processLogStructuredLinePattern.FindStringSubmatch(clean)
	if len(matches) != 4 {
		return compactProcessLogEntry{}, false
	}
	entry := compactProcessLogEntry{
		Level:  strings.TrimSpace(matches[1]),
		Prefix: strings.TrimSpace(matches[2]),
	}
	message := strings.TrimSpace(matches[3])
	parts := splitCompactProcessLogFields(message)
	if len(parts) == 0 {
		return entry, true
	}
	stem := make([]string, 0, len(parts))
	counts := make([]compactProcessLogToken, 0, 4)
	extra := make([]string, 0, len(parts))
	fields := make(map[string]string, len(parts))
	for _, part := range parts {
		key, value, ok := strings.Cut(part, "=")
		if !ok {
			stem = append(stem, part)
			continue
		}
		key = strings.TrimSpace(key)
		value = compactProcessLogFieldValue(value)
		fields[key] = value
		switch key {
		case "finished", "completed":
			counts = append(counts, compactProcessLogToken{Key: "done", Value: value})
		case "running":
			counts = append(counts, compactProcessLogToken{Key: "run", Value: value})
		case "failed":
			counts = append(counts, compactProcessLogToken{Key: "fail", Value: value})
		case "stopped":
			counts = append(counts, compactProcessLogToken{Key: "stop", Value: value})
		case "pending":
			counts = append(counts, compactProcessLogToken{Key: "pend", Value: value})
		case "total":
			counts = append(counts, compactProcessLogToken{Key: "total", Value: value})
		case "source_id", "artifact_id", "artifact_ref", "repo_id", "repo_label", "root", "repo_root", "logfile", "stderr_log":
			// Keep these in the field map for raw/full-line inspection, but drop them from compact mode.
			continue
		default:
			extra = append(extra, part)
		}
	}
	entry.Stem = strings.Join(stem, " ")
	entry.Counts = counts
	entry.Extra = extra
	entry.Fields = fields
	return entry, true
}

// renderCompactProcessLogEntry restyles one compact log entry using existing TUI colors.
func renderCompactProcessLogEntry(entry compactProcessLogEntry) string {
	segments := make([]string, 0, 5)
	promoted := compactPromotedIdentityKeys(entry)
	expectedGoplsShutdownNoise := isExpectedCompactGoplsShutdownNoise(entry)
	if entry.Level != "" {
		segments = append(segments, processLogLevelStyle(entry.Level).Render(entry.Level))
	}
	if countSummary := renderCompactProcessLogCounts(entry.Counts); countSummary != "" {
		segments = append(segments, countSummary)
	}
	if entry.Prefix != "" {
		segments = append(segments, processLogPrefixStyle().Render(entry.Prefix))
	}
	if identitySummary := renderCompactProcessLogIdentity(entry); identitySummary != "" {
		segments = append(segments, identitySummary)
	}
	messageParts := make([]string, 0, 2)
	if strings.TrimSpace(entry.Stem) != "" {
		messageStyle := plainOptionStyle()
		if expectedGoplsShutdownNoise {
			messageStyle = subtleStyle()
		}
		messageParts = append(messageParts, messageStyle.Render(entry.Stem))
	}
	if metaSummary := renderCompactProcessLogMeta(entry, promoted, expectedGoplsShutdownNoise); metaSummary != "" {
		messageParts = append(messageParts, metaSummary)
	}
	if len(messageParts) > 0 {
		segments = append(segments, strings.Join(messageParts, " "))
	}
	return strings.Join(segments, "  ")
}

// renderCompactProcessLogCounts front-loads the most important progress signal in one short summary.
func renderCompactProcessLogCounts(tokens []compactProcessLogToken) string {
	if len(tokens) == 0 {
		return ""
	}
	values := make(map[string]string, len(tokens))
	for _, token := range tokens {
		values[token.Key] = token.Value
	}
	parts := make([]string, 0, 4)
	if done, ok := values["done"]; ok {
		if total, ok := values["total"]; ok {
			parts = append(parts, processLogCountStyle("done").Render(done+"/"+total))
			delete(values, "total")
		} else {
			parts = append(parts, processLogCountStyle("done").Render("done="+done))
		}
		delete(values, "done")
	}
	for _, key := range []string{"run", "fail", "stop", "pend", "total"} {
		value, ok := values[key]
		if !ok {
			continue
		}
		if value == "0" && key != "run" && key != "total" {
			continue
		}
		parts = append(parts, processLogCountStyle(key).Render(key+"="+value))
	}
	return strings.Join(parts, " ")
}

// renderCompactProcessLogIdentity keeps only the most useful non-redundant identity fields for compact mode.
func renderCompactProcessLogIdentity(entry compactProcessLogEntry) string {
	if len(entry.Fields) == 0 {
		return ""
	}
	parts := make([]string, 0, 4)
	if artifact := compactArtifactLabel(entry.Fields); artifact != "" {
		parts = append(parts, processLogArtifactStyle().Render(artifact))
	}
	if value := compactIdentityValue(entry.Fields, "version"); value != "" {
		parts = append(parts, processLogRefStyle().Render(shortCompactRef(value)))
	} else if value := compactIdentityValue(entry.Fields, "selected_ref"); value != "" {
		parts = append(parts, processLogRefStyle().Render(shortCompactRef(value)))
	} else if value := compactIdentityValue(entry.Fields, "commit"); value != "" {
		parts = append(parts, processLogRunStyle().Render(shortCompactValue(value, 8)))
	}
	if strings.Contains(strings.ToLower(entry.Stem), "child") || entry.Level == "ERRO" || entry.Level == "FATA" {
		if childID := compactIdentityValue(entry.Fields, "child_id"); childID != "" {
			parts = append(parts, processLogRunStyle().Render("child="+childID))
		}
	}
	if runID := compactIdentityValue(entry.Fields, "run_id"); runID != "" && shouldShowCompactRunID(entry) {
		parts = append(parts, processLogRunStyle().Render("run="+shortCompactRunID(runID)))
	}
	if nodeType := compactIdentityValue(entry.Fields, "node_type"); nodeType != "" && shouldShowCompactNodeIdentity(entry) {
		parts = append(parts, processLogRunStyle().Render("node="+nodeType))
	}
	if workID := compactIdentityValue(entry.Fields, "work_id"); workID != "" && shouldShowCompactNodeIdentity(entry) {
		parts = append(parts, processLogRunStyle().Render("work="+shortCompactValue(workID, 12)))
	}
	return strings.Join(parts, " ")
}

// compactPromotedIdentityKeys reports which structured keys were already surfaced in the leading identity strip.
func compactPromotedIdentityKeys(entry compactProcessLogEntry) map[string]struct{} {
	promoted := make(map[string]struct{}, 4)
	if compactArtifactLabel(entry.Fields) != "" {
		for _, key := range []string{"artifact_id", "repo_id", "repo_label", "artifact_ref", "source_id"} {
			if compactIdentityValue(entry.Fields, key) != "" {
				promoted[key] = struct{}{}
				break
			}
		}
	}
	if compactIdentityValue(entry.Fields, "version") != "" {
		promoted["version"] = struct{}{}
	} else if compactIdentityValue(entry.Fields, "selected_ref") != "" {
		promoted["selected_ref"] = struct{}{}
	} else if compactIdentityValue(entry.Fields, "commit") != "" {
		promoted["commit"] = struct{}{}
	}
	if strings.Contains(strings.ToLower(entry.Stem), "child") || entry.Level == "ERRO" || entry.Level == "FATA" {
		if compactIdentityValue(entry.Fields, "child_id") != "" {
			promoted["child_id"] = struct{}{}
		}
	}
	if compactIdentityValue(entry.Fields, "run_id") != "" && shouldShowCompactRunID(entry) {
		promoted["run_id"] = struct{}{}
	}
	if compactIdentityValue(entry.Fields, "node_type") != "" && shouldShowCompactNodeIdentity(entry) {
		promoted["node_type"] = struct{}{}
	}
	if compactIdentityValue(entry.Fields, "work_id") != "" && shouldShowCompactNodeIdentity(entry) {
		promoted["work_id"] = struct{}{}
	}
	return promoted
}

// renderCompactProcessLogMeta renders compact trailing metadata for visible structured fields.
func renderCompactProcessLogMeta(entry compactProcessLogEntry, promoted map[string]struct{}, expectedGoplsShutdownNoise bool) string {
	if len(entry.Fields) == 0 {
		return ""
	}
	parts := make([]string, 0, 8)
	seen := make(map[string]struct{}, 12)
	for key := range promoted {
		seen[key] = struct{}{}
	}
	if compactIdentityValue(entry.Fields, "run_id") != "" && !shouldShowCompactRunID(entry) {
		seen["run_id"] = struct{}{}
	}
	for _, key := range []string{"source", "target", "phase", "method", "rpc_method", "path", "status"} {
		if value := compactIdentityValue(entry.Fields, key); value != "" {
			parts = append(parts, renderCompactProcessLogMetaToken(key, value, false))
			seen[key] = struct{}{}
		}
	}
	if value := compactProcessLogValue(entry.Fields, "enrichment_targets", "tasks", "work_items"); value != "" {
		parts = append(parts, renderCompactProcessLogMetaToken("enrichment_targets", shortCompactValue(value, 12), false))
		seen["enrichment_targets"] = struct{}{}
		seen["tasks"] = struct{}{}
		seen["work_items"] = struct{}{}
	}
	for _, key := range []string{"metadata_touched", "rows_reopened", "metadata_only", "definition_changed"} {
		if value := compactIdentityValue(entry.Fields, key); value != "" {
			parts = append(parts, renderCompactProcessLogMetaToken(key, shortCompactValue(value, 12), false))
			seen[key] = struct{}{}
		}
	}
	if value := compactProcessLogValue(entry.Fields, "enrichment_reused", "copy_forwarded"); value != "" {
		parts = append(parts, renderCompactProcessLogMetaToken("enrichment_reused", shortCompactValue(value, 12), false))
		seen["enrichment_reused"] = struct{}{}
		seen["copy_forwarded"] = struct{}{}
	}
	for _, candidate := range compactProcessLogMetaCandidates(entry) {
		if value := compactProcessLogValue(entry.Fields, candidate.prefer, candidate.aliases...); value != "" {
			parts = append(parts, renderCompactProcessLogMetaToken(candidate.label, shortCompactValue(value, 24), false))
			seen[candidate.prefer] = struct{}{}
			for _, alias := range candidate.aliases {
				seen[alias] = struct{}{}
			}
		}
	}
	for _, key := range []string{"snapshot", "ingest_snapshot", "embedded", "reembedded", "summarized", "degraded", "skipped", "pid", "id"} {
		if value := compactIdentityValue(entry.Fields, key); value != "" {
			parts = append(parts, renderCompactProcessLogMetaToken(key, shortCompactValue(value, 12), false))
			seen[key] = struct{}{}
		}
	}
	if errValue := compactIdentityValue(entry.Fields, "err"); errValue != "" {
		if !strings.EqualFold(strings.TrimSpace(entry.Stem), "gopls exited") || strings.TrimSpace(errValue) != "<nil>" {
			parts = append(parts, renderCompactProcessLogMetaToken("err", shortCompactValue(errValue, 48), expectedGoplsShutdownNoise))
		}
		seen["err"] = struct{}{}
	}
	extraCount := 0
	for _, part := range entry.Extra {
		key, _, ok := strings.Cut(part, "=")
		if !ok {
			continue
		}
		key = strings.TrimSpace(key)
		if key == "" {
			continue
		}
		if _, ok := seen[key]; ok {
			continue
		}
		if shouldHideCompactExtraKey(key, entry) {
			continue
		}
		value := compactIdentityValue(entry.Fields, key)
		if value == "" {
			continue
		}
		parts = append(parts, renderCompactProcessLogMetaToken(key, value, false))
		seen[key] = struct{}{}
		extraCount++
		if extraCount >= 3 {
			break
		}
	}
	return strings.Join(parts, " ")
}

// shouldHideCompactExtraKey reports whether one overflow metadata key is too verbose for compact mode.
func shouldHideCompactExtraKey(key string, entry compactProcessLogEntry) bool {
	key = strings.TrimSpace(key)
	if key == "" {
		return true
	}
	switch key {
	case "summary_provider_ref", "summary_cost_source", "summary_pricing_mode", "summary_pricing_version",
		"embedding_provider_ref", "embedding_cost_source", "embedding_pricing_mode", "embedding_pricing_version",
		"provider_ref", "cost_source", "pricing_mode", "pricing_version",
		"usage_input_tokens", "usage_output_tokens", "reconciled_cost_usd":
		return true
	}
	if isCompactLLMCallCompletion(entry) {
		switch key {
		case "operation":
			return false
		default:
			return true
		}
	}
	return false
}

// compactMetaCandidate stores one structured metadata field considered for compact log rendering.
type compactMetaCandidate struct {
	label   string
	prefer  string
	aliases []string
}

// compactProcessLogMetaCandidates chooses a small, readable metadata set for compact log mode.
func compactProcessLogMetaCandidates(entry compactProcessLogEntry) []compactMetaCandidate {
	if isCompactLLMCallCompletion(entry) {
		return []compactMetaCandidate{
			{label: "provider", prefer: "provider_type"},
			{label: "model", prefer: "model_reported", aliases: []string{"model_requested"}},
			{label: "estimated_cost_usd", prefer: "estimated_cost_usd"},
			{label: "usage_total_tokens", prefer: "usage_total_tokens"},
		}
	}
	if isCompactRunCompletion(entry) {
		return []compactMetaCandidate{
			{label: "summary_calls", prefer: "summary_calls"},
			{label: "embedding_calls", prefer: "embedding_calls"},
			{label: "summary_provider", prefer: "summary_provider_type"},
			{label: "summary_model", prefer: "summary_model_reported", aliases: []string{"summary_model_requested"}},
			{label: "embedding_provider", prefer: "embedding_provider_type"},
			{label: "embedding_model", prefer: "embedding_model_reported", aliases: []string{"embedding_model_requested"}},
			{label: "estimated_cost_usd", prefer: "estimated_cost_usd"},
			{label: "provider_reported_cost_usd", prefer: "provider_reported_cost_usd"},
			{label: "usage_total_tokens", prefer: "usage_total_tokens"},
		}
	}
	return []compactMetaCandidate{
		{label: "summary_calls", prefer: "summary_calls"},
		{label: "embedding_calls", prefer: "embedding_calls"},
		{label: "estimated_cost_usd", prefer: "estimated_cost_usd"},
		{label: "usage_total_tokens", prefer: "usage_total_tokens"},
	}
}

// isCompactLLMCallCompletion reports whether one compact line describes a single provider call completion.
func isCompactLLMCallCompletion(entry compactProcessLogEntry) bool {
	return strings.EqualFold(strings.TrimSpace(entry.Stem), "llm call completed")
}

// isCompactRunCompletion reports whether one compact line describes an ingest/enrichment completion summary.
func isCompactRunCompletion(entry compactProcessLogEntry) bool {
	switch strings.ToLower(strings.TrimSpace(entry.Stem)) {
	case "embedding run completed", "enrichment run completed":
		return true
	default:
		return false
	}
}

// renderCompactProcessLogMetaToken styles one compact metadata key/value pair.
func renderCompactProcessLogMetaToken(key string, value string, deEmphasize bool) string {
	key = strings.TrimSpace(key)
	value = strings.TrimSpace(compactMetaValue(key, value))
	displayKey := compactMetaDisplayKey(key)
	if displayKey == "" {
		return value
	}
	if deEmphasize {
		return subtleStyle().Bold(true).Render(displayKey) + subtleStyle().Render("=") + subtleStyle().Render(value)
	}
	return processLogMetaKeyStyle(key).Render(displayKey) + subtleStyle().Render("=") + processLogMetaValueStyle(key).Render(value)
}

// compactMetaDisplayKey shortens verbose structured keys for compact process-log mode.
func compactMetaDisplayKey(key string) string {
	switch strings.TrimSpace(key) {
	case "summary_calls":
		return "summary"
	case "embedding_calls":
		return "embedding"
	case "enrichment_targets":
		return "targets"
	case "enrichment_reused":
		return "reused"
	case "metadata_touched":
		return "touched"
	case "rows_reopened":
		return "reopened"
	case "metadata_only":
		return "metadata"
	case "definition_changed":
		return "changed"
	case "summary_provider_type":
		return "summary_provider"
	case "summary_model_requested", "summary_model_reported":
		return "summary_model"
	case "embedding_provider_type":
		return "embedding_provider"
	case "embedding_model_requested", "embedding_model_reported":
		return "embedding_model"
	case "provider_type":
		return "provider"
	case "model_requested", "model_reported":
		return "model"
	case "estimated_cost_usd":
		return "estimated"
	case "provider_reported_cost_usd":
		return "provider_cost"
	case "reconciled_cost_usd":
		return "reconciled"
	case "usage_total_tokens":
		return "tokens"
	case "usage_input_tokens":
		return "in"
	case "usage_output_tokens":
		return "out"
	default:
		return key
	}
}

// isExpectedCompactGoplsShutdownNoise reports whether compact mode should de-emphasize a debug-only gopls shutdown line.
func isExpectedCompactGoplsShutdownNoise(entry compactProcessLogEntry) bool {
	if strings.TrimSpace(entry.Level) != "DEBU" {
		return false
	}
	errValue := strings.ToLower(strings.TrimSpace(compactIdentityValue(entry.Fields, "err")))
	switch strings.ToLower(strings.TrimSpace(entry.Stem)) {
	case "gopls shutdown requested":
		return true
	case "gopls request write failed":
		if errValue == "" {
			return false
		}
		return strings.EqualFold(compactIdentityValue(entry.Fields, "method"), "shutdown") && strings.Contains(errValue, "broken pipe")
	case "gopls notification write failed":
		if errValue == "" {
			return false
		}
		return strings.EqualFold(compactIdentityValue(entry.Fields, "method"), "exit") && strings.Contains(errValue, "broken pipe")
	case "gopls exited":
		if errValue == "" {
			return false
		}
		return errValue == "<nil>" || strings.Contains(errValue, "broken pipe") || strings.Contains(errValue, "signal: killed")
	case "gopls exited after kill":
		if errValue == "" {
			return false
		}
		return strings.Contains(errValue, "killed")
	default:
		return false
	}
}

// splitCompactProcessLogFields tokenizes one structured log payload while preserving quoted values.
func splitCompactProcessLogFields(message string) []string {
	message = strings.TrimSpace(message)
	if message == "" {
		return nil
	}
	tokens := make([]string, 0, 8)
	var current strings.Builder
	inQuote := false
	escaped := false
	for _, r := range message {
		switch {
		case escaped:
			current.WriteRune(r)
			escaped = false
		case r == '\\':
			current.WriteRune(r)
			escaped = inQuote
		case r == '"':
			current.WriteRune(r)
			inQuote = !inQuote
		case unicode.IsSpace(r) && !inQuote:
			if current.Len() > 0 {
				tokens = append(tokens, current.String())
				current.Reset()
			}
		default:
			current.WriteRune(r)
		}
	}
	if current.Len() > 0 {
		tokens = append(tokens, current.String())
	}
	return tokens
}

// compactProcessLogFieldValue normalizes one structured value for compact rendering.
func compactProcessLogFieldValue(raw string) string {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return ""
	}
	if unquoted, err := strconv.Unquote(raw); err == nil {
		return unquoted
	}
	return strings.Trim(raw, `"`)
}

// compactIdentityValue returns one compact identity value by key.
func compactIdentityValue(identityMap map[string]string, key string) string {
	if identityMap == nil {
		return ""
	}
	return strings.TrimSpace(identityMap[key])
}

// compactProcessLogValue returns the first non-empty value from the preferred key or fallback aliases.
func compactProcessLogValue(identityMap map[string]string, preferred string, aliases ...string) string {
	if value := compactIdentityValue(identityMap, preferred); value != "" {
		return value
	}
	for _, alias := range aliases {
		if value := compactIdentityValue(identityMap, alias); value != "" {
			return value
		}
	}
	return ""
}

// compactArtifactLabel returns the primary artifact/module label for compact mode.
func compactArtifactLabel(fields map[string]string) string {
	for _, key := range []string{"artifact_id", "repo_id", "repo_label", "artifact_ref", "source_id"} {
		if value := compactIdentityValue(fields, key); value != "" {
			return shortCompactScope(value)
		}
	}
	return ""
}

// compactMetaValue trims one metadata value using field-aware rules.
func compactMetaValue(key string, value string) string {
	key = strings.TrimSpace(key)
	switch key {
	case "estimated_cost_usd", "provider_reported_cost_usd", "reconciled_cost_usd":
		if parsed, err := strconv.ParseFloat(strings.TrimSpace(value), 64); err == nil {
			formatted := strconv.FormatFloat(parsed, 'f', 6, 64)
			formatted = strings.TrimRight(strings.TrimRight(formatted, "0"), ".")
			if formatted != "" {
				return formatted
			}
		}
		return value
	case "source", "target":
		return shortCompactScopedRefWithLimit(value, 44)
	case "source_id", "artifact_id", "artifact_ref", "repo_id", "repo_label":
		return shortCompactScopedRefWithLimit(value, 24)
	case "version", "selected_ref":
		return shortCompactRef(value)
	case "run_id":
		return shortCompactRunID(value)
	case "commit":
		return shortCompactValue(value, 8)
	case "summary_provider_ref", "embedding_provider_ref", "provider_ref":
		return shortCompactScope(value)
	case "summary_model_requested", "summary_model_reported", "embedding_model_requested", "embedding_model_reported", "model_requested", "model_reported":
		return shortCompactValue(value, 24)
	case "summary_pricing_version", "embedding_pricing_version", "pricing_version":
		return shortCompactValue(value, 20)
	case "path", "endpoint":
		return shortCompactPathValue(value, 24)
	case "remote", "listen_addr":
		return shortCompactTailValue(value, 20)
	default:
		if compactMetaLooksScoped(key, value) {
			return shortCompactScopedRefWithLimit(value, 24)
		}
		if compactMetaLooksPathlike(key, value) {
			return shortCompactPathValue(value, 32)
		}
		return value
	}
}

// compactMetaLooksScoped reports whether one metadata key/value pair likely represents a repo/module-style scoped identifier.
func compactMetaLooksScoped(key string, value string) bool {
	value = strings.TrimSpace(value)
	if value == "" {
		return false
	}
	if strings.Contains(value, "github.com/") || strings.Contains(value, "charm.land/") {
		return true
	}
	if strings.Contains(key, "artifact") || strings.Contains(key, "repo") || strings.Contains(key, "source") || strings.Contains(key, "target") {
		return strings.Contains(value, "/")
	}
	return false
}

// compactMetaLooksPathlike reports whether one metadata key/value pair likely benefits from suffix-preserving truncation.
func compactMetaLooksPathlike(key string, value string) bool {
	value = strings.TrimSpace(value)
	if value == "" {
		return false
	}
	if strings.HasPrefix(value, "/") || strings.Contains(value, "://") {
		return true
	}
	if strings.Contains(key, "path") || strings.Contains(key, "root") || strings.Contains(key, "dir") || strings.Contains(key, "file") || strings.Contains(key, "log") {
		return true
	}
	return false
}

// shortCompactValue trims one long compact metadata value to preserve viewport width.
func shortCompactValue(value string, limit int) string {
	value = strings.TrimSpace(value)
	if limit < 4 || len(value) <= limit {
		return value
	}
	if limit <= 3 {
		return value[:limit]
	}
	return value[:limit-3] + "..."
}

// shortCompactTailValue trims one long value while preserving the distinctive suffix.
func shortCompactTailValue(value string, limit int) string {
	value = strings.TrimSpace(value)
	if limit < 4 || len(value) <= limit {
		return value
	}
	return "..." + value[len(value)-limit+3:]
}

// shortCompactPathValue trims one path-like value while preserving complete trailing segments when possible.
func shortCompactPathValue(value string, limit int) string {
	value = strings.TrimSpace(value)
	if limit < 4 || len(value) <= limit {
		return value
	}
	trimmed := strings.TrimRight(value, "/")
	parts := strings.Split(trimmed, "/")
	for keep := len(parts); keep >= 2; keep-- {
		candidate := ".../" + strings.Join(parts[len(parts)-keep:], "/")
		if len(candidate) <= limit {
			return candidate
		}
	}
	return shortCompactTailValue(value, limit)
}

// shortCompactRef trims one version or selected ref while preserving the most distinctive suffix.
func shortCompactRef(ref string) string {
	ref = strings.TrimSpace(ref)
	if ref == "" {
		return ""
	}
	return shortCompactTailValue(ref, 18)
}

// shortCompactScopedRef keeps the distinctive artifact/repo suffix and any branch/ref tail.
func shortCompactScopedRefWithLimit(value string, limit int) string {
	value = strings.TrimSpace(value)
	if value == "" {
		return ""
	}
	scope := value
	refSuffix := ""
	if before, after, ok := strings.Cut(value, "@"); ok {
		scope = before
		refSuffix = "@" + after
	}
	short := shortCompactScope(scope)
	if refSuffix == "" {
		return short
	}
	combined := short + refSuffix
	if len(combined) <= limit {
		return combined
	}
	branch := strings.TrimPrefix(refSuffix, "@")
	minBranchBudget := 8
	if minBranchBudget > limit-1 {
		minBranchBudget = limit - 1
	}
	if minBranchBudget < 4 {
		minBranchBudget = 4
	}
	scopeBudget := limit - 1 - minBranchBudget
	if scopeBudget >= 4 && len(short) > scopeBudget {
		short = shortCompactTailValue(short, scopeBudget)
	}
	budget := limit - len(short) - 1
	if budget < 4 {
		if scopeBudget < 4 {
			return shortCompactTailValue(short+"@"+shortCompactBranchRef(branch, 4), limit)
		}
		short = shortCompactTailValue(short, scopeBudget)
		budget = limit - len(short) - 1
	}
	return short + "@" + shortCompactBranchRef(branch, budget)
}

// shortCompactBranchRef keeps the most meaningful branch suffix for compact scoped refs.
func shortCompactBranchRef(branch string, limit int) string {
	branch = strings.TrimSpace(branch)
	if limit < 4 || len(branch) <= limit {
		return branch
	}
	if idx := strings.LastIndex(branch, "/"); idx > 0 {
		tail := branch[idx+1:]
		candidate := ".../" + tail
		if len(candidate) <= limit {
			return candidate
		}
		if parts := strings.Split(tail, "-"); len(parts) > 1 {
			for keep := len(parts) - 1; keep >= 2; keep-- {
				candidate = ".../" + strings.Join(parts[len(parts)-keep:], "-")
				if len(candidate) <= limit {
					return candidate
				}
			}
		}
		if limit > 4 {
			return ".../" + tail[len(tail)-(limit-4):]
		}
	}
	return shortCompactTailValue(branch, limit)
}

// shortCompactRunID keeps the distinctive suffix of one inspect run identifier.
func shortCompactRunID(runID string) string {
	if strings.TrimSpace(runID) == "" {
		return ""
	}
	if strings.HasPrefix(runID, "inspect-") {
		return shortCompactValue(runID, 18)
	}
	return shortCompactValue(runID, 18)
}

// shouldShowCompactRunID reports whether compact mode benefits from showing the run identifier.
func shouldShowCompactRunID(entry compactProcessLogEntry) bool {
	if compactIdentityValue(entry.Fields, "run_id") == "" {
		return false
	}
	if entry.Level == "ERRO" || entry.Level == "FATA" {
		return true
	}
	lowerStem := strings.ToLower(entry.Stem)
	for _, phrase := range []string{
		"ingest run",
		"enrichment run",
		"run completed",
		"run starting",
		"run started",
		"run failed",
	} {
		if strings.Contains(lowerStem, phrase) {
			return true
		}
	}
	return false
}

// shouldShowCompactNodeIdentity reports whether compact mode benefits from showing node details.
func shouldShowCompactNodeIdentity(entry compactProcessLogEntry) bool {
	return strings.Contains(strings.ToLower(entry.Stem), "node")
}

// shortCompactScope keeps the most distinctive trailing path segments of one scope identifier.
func shortCompactScope(scope string) string {
	scope = strings.TrimSpace(scope)
	if scope == "" {
		return ""
	}
	if before, _, ok := strings.Cut(scope, "@"); ok {
		scope = before
	}
	parts := strings.Split(scope, "/")
	if len(parts) <= 1 {
		return scope
	}
	if strings.Contains(parts[0], ".") {
		if len(parts) == 3 {
			return parts[2]
		}
		return strings.Join(parts[2:], "/")
	}
	if len(parts) <= 3 {
		return scope
	}
	return strings.Join(parts[len(parts)-2:], "/")
}

// applyProcessLogFilter updates viewport content from in-memory raw logs and current filter text.
func (c *chatScreen) applyProcessLogFilter(atBottom bool) {
	if c == nil {
		return
	}
	oldOffset := c.logView.YOffset
	allLines := c.rawProcessLogLines
	filterText := strings.TrimSpace(c.logsFilterInput.Value())
	c.totalProcessLogLines = len(allLines)
	filtered := make([]string, 0, len(allLines))
	for _, line := range allLines {
		level := detectProcessLogLevel(line)
		if !c.logsLevelFilters.includes(level) {
			continue
		}
		if !processLogTextMatches(line, filterText, c.logsMatchMode) {
			continue
		}
		filtered = append(filtered, line)
	}
	c.filteredRawProcessLogLines = append(c.filteredRawProcessLogLines[:0], filtered...)
	c.filteredProcessLogLines = len(filtered)
	c.filteredProcessLogText = strings.Join(filtered, "\n")
	displayLines := filtered
	if c.logsDisplayMode == processLogDisplayCompact {
		displayLines = compactProcessLogLines(filtered)
	}
	displayText := strings.Join(displayLines, "\n")
	if c.filteredProcessLogLines == 0 && c.totalProcessLogLines > 0 {
		displayText = "No log lines match the current filters."
	}
	setViewportContent(&c.logView, displayText, false, atBottom, oldOffset)
}

// detectProcessLogLevel classifies one log line into a coarse level bucket.
func detectProcessLogLevel(line string) processLogLevel {
	clean := strings.TrimSpace(ansi.Strip(line))
	if clean == "" {
		return processLogLevelOther
	}
	fields := strings.Fields(strings.ToUpper(clean))
	limit := len(fields)
	if limit > 8 {
		limit = 8
	}
	for i := 0; i < limit; i++ {
		token := trimProcessLogLevelToken(fields[i])
		level, ok := processLogLevelFromToken(token)
		if ok {
			return level
		}
	}
	return processLogLevelOther
}

// processLogLevelFromToken maps one normalized token to a known level bucket.
func processLogLevelFromToken(token string) (processLogLevel, bool) {
	switch token {
	case "INFO":
		return processLogLevelInfo, true
	case "WARN", "WARNING":
		return processLogLevelWarn, true
	case "ERRO", "ERROR":
		return processLogLevelError, true
	case "DEBU", "DEBUG":
		return processLogLevelDebug, true
	case "FATA", "FATAL":
		return processLogLevelFatal, true
	default:
		return processLogLevelOther, false
	}
}

// trimProcessLogLevelToken trims punctuation around candidate level tokens.
func trimProcessLogLevelToken(token string) string {
	return strings.Trim(token, "[](){}<>,.:;\"'`")
}

// processLogTextMatches reports whether one line matches the active text query and mode.
func processLogTextMatches(line string, query string, mode processLogMatchMode) bool {
	query = strings.TrimSpace(strings.ToLower(query))
	if query == "" {
		return true
	}
	lowerLine := strings.ToLower(line)
	switch mode {
	case processLogMatchFuzzy:
		return fuzzySubsequenceQueryMatch(lowerLine, query)
	default:
		return strings.Contains(lowerLine, query)
	}
}

// fuzzySubsequenceQueryMatch returns true when every query token is a subsequence of one line.
func fuzzySubsequenceQueryMatch(line string, query string) bool {
	for _, token := range strings.Fields(query) {
		if !fuzzySubsequenceMatch(line, token) {
			return false
		}
	}
	return true
}

// fuzzySubsequenceMatch reports whether all query runes appear in order within one line.
func fuzzySubsequenceMatch(line string, token string) bool {
	if token == "" {
		return true
	}
	tokenRunes := []rune(token)
	matched := 0
	for _, r := range line {
		if r == tokenRunes[matched] {
			matched++
			if matched == len(tokenRunes) {
				return true
			}
		}
	}
	return false
}

// resetProcessLogsState clears selected process metadata and derived viewport/filter snapshots.
func (c *chatScreen) resetProcessLogsState() {
	if c == nil {
		return
	}
	c.activeProcessKind = ""
	c.activeProcessID = ""
	c.activeProcessTitle = ""
	c.activeProcessLogFile = ""
	c.activeProcessLogs = nil
	c.rawProcessLogLines = nil
	c.filteredProcessLogText = ""
	c.filteredProcessLogLines = 0
	c.totalProcessLogLines = 0
	c.filteredRawProcessLogLines = nil
	c.logsCopyStatus = ""
	c.logView.SetContent("")
}

// activateConversation switches to conversation mode and restores input focus.
func (c *chatScreen) activateConversation() {
	c.view = workspaceViewConversation
	c.logsFilterActive = false
	c.logsFilterInput.Blur()
	c.syncComposerForActiveSession()
	c.ensureViewport()
	if c.focus == chatFocusInput {
		c.textarea.Focus()
	}
}

// selectProcess selects a process and switches the main viewport to logs mode.
func (c *chatScreen) selectProcess(kind string, id string) {
	if c == nil {
		return
	}
	kind = strings.TrimSpace(kind)
	id = strings.TrimSpace(id)
	if kind == "" || id == "" {
		return
	}
	for index, item := range c.procList.Items() {
		process, ok := item.(processListItem)
		if !ok {
			continue
		}
		if strings.TrimSpace(process.kind) == kind && strings.TrimSpace(process.id) == id {
			c.procList.Select(index)
			c.syncActiveProcessFromList()
			c.view = workspaceViewProcessLogs
			if c.width > 0 && c.height > 0 {
				c.resizeLogsFilterInput()
				c.resizeLogViewport()
			}
			c.setFocus(chatFocusViewport)
			return
		}
	}
}

// mainFooterInnerHeight returns the fixed content height for the lower pane.
func (c *chatScreen) mainFooterInnerHeight() int {
	if c == nil {
		return 1
	}
	if c.view == workspaceViewProcessLogs {
		return processLogsFooterInnerHeight
	}
	if c.store != nil {
		if session := c.store.activeSession(); session != nil && session.Kind == chatKindGraphExplorer {
			return explorerFooterInnerHeight
		}
	}
	return conversationFooterInnerHeight
}

// chatBodyInnerHeight returns the available content height for the message viewport + pending rows.
func (c *chatScreen) chatBodyInnerHeight() int {
	if c == nil {
		return 5
	}
	_, frameHeight := chatPaneFrameSize()
	inputInnerHeight := c.mainFooterInnerHeight()
	inputOuterHeight := inputInnerHeight + frameHeight
	bodyOuterHeight := c.height - inputOuterHeight
	minBodyOuter := frameHeight + 1
	if bodyOuterHeight < minBodyOuter {
		bodyOuterHeight = minBodyOuter
	}
	bodyInnerHeight := bodyOuterHeight - frameHeight
	if bodyInnerHeight < 1 {
		bodyInnerHeight = 1
	}
	return bodyInnerHeight
}

// pendingStatusLabel returns the spinner/status text rendered below the viewport while pending.
func (c *chatScreen) pendingStatusLabel(session *chatSession) string {
	if c == nil || session == nil || !session.Pending {
		return ""
	}
	label := strings.TrimSpace(session.PendingStatus)
	if label == "" {
		label = "Waiting for assistant response..."
	}
	return c.normalizePendingLabel(fmt.Sprintf("%s %s", c.spinner.View(), label))
}

// pendingMetaLines returns how many lines are reserved for pending rows beneath the viewport.
func (c *chatScreen) pendingMetaLines(session *chatSession) int {
	if c == nil || session == nil || !session.Pending {
		return 0
	}
	lines := 0
	if !session.PendingProgressLive && len(session.PendingSteps) > 0 {
		lines += 1 + lipgloss.Height(hintStyle().Render(strings.Join(session.PendingSteps, "\n")))
	}
	if status := c.pendingStatusLabel(session); status != "" {
		lines += 1 + lipgloss.Height(hintStyle().Render(status))
	}
	return lines
}

// normalizePendingLabel keeps pending rows to one visual line so they don't wrap the layout.
func (c *chatScreen) normalizePendingLabel(label string) string {
	label = strings.Join(strings.Fields(strings.TrimSpace(label)), " ")
	if label == "" {
		return ""
	}
	max := c.chatInnerWidth() - 4
	if max < 24 {
		max = 24
	}
	runes := []rune(label)
	if len(runes) <= max {
		return label
	}
	if max <= 3 {
		return string(runes[:max])
	}
	return string(runes[:max-3]) + "..."
}

// normalizeLogsFooterLine keeps process-log footer status to one visual line.
func (c *chatScreen) normalizeLogsFooterLine(line string) string {
	line = strings.Join(strings.Fields(strings.TrimSpace(line)), " ")
	if line == "" {
		return ""
	}
	max := c.chatInnerWidth() - 2
	if max < 24 {
		max = 24
	}
	runes := []rune(line)
	if len(runes) <= max {
		return line
	}
	if max <= 3 {
		return string(runes[:max])
	}
	return string(runes[:max-3]) + "..."
}

// newProcessLogFilterSettingsModal builds the process log filter settings modal.
func (c *chatScreen) newProcessLogFilterSettingsModal() *modal {
	if c == nil {
		return nil
	}
	if !c.logsFilterModalActive {
		c.beginProcessLogFilterModal()
	}
	options := []modalOption{
		{Label: fmt.Sprintf("Display: %s", c.logsFilterModalDisplayMode.String()), Value: "logs-filter:toggle:display"},
		{Label: fmt.Sprintf("Match mode: %s", c.logsFilterModalMode.String()), Value: "logs-filter:toggle:mode"},
		{Label: fmt.Sprintf("INFO level: %s", onOffLabel(c.logsFilterModalLevels.ShowInfo)), Value: "logs-filter:toggle:info"},
		{Label: fmt.Sprintf("WARN level: %s", onOffLabel(c.logsFilterModalLevels.ShowWarn)), Value: "logs-filter:toggle:warn"},
		{Label: fmt.Sprintf("ERROR level: %s", onOffLabel(c.logsFilterModalLevels.ShowError)), Value: "logs-filter:toggle:error"},
		{Label: fmt.Sprintf("DEBUG level: %s", onOffLabel(c.logsFilterModalLevels.ShowDebug)), Value: "logs-filter:toggle:debug"},
		{Label: fmt.Sprintf("FATAL level: %s", onOffLabel(c.logsFilterModalLevels.ShowFatal)), Value: "logs-filter:toggle:fatal"},
		{Label: fmt.Sprintf("OTHER level: %s", onOffLabel(c.logsFilterModalLevels.ShowOther)), Value: "logs-filter:toggle:other"},
		{Label: "Inspect full line…", Value: "logs-filter:inspect-line"},
		{Label: "Reset filters", Value: "logs-filter:reset"},
	}
	return newMenuModalWithSelection(
		"Log settings",
		[]string{"Toggle display mode, match mode, and visible log levels.", "Use Inspect full line… to open one wrapped raw log line.", "Use Reset filters to restore defaults."},
		options,
		modalIDLogsFilterSettings,
		c.logsFilterModalSelection,
	)
}

// beginProcessLogFilterModal starts one modal edit session from current active log filters.
func (c *chatScreen) beginProcessLogFilterModal() {
	if c == nil {
		return
	}
	c.logsFilterActive = false
	c.logsFilterInput.Blur()
	c.logsFilterModalActive = true
	c.logsFilterModalSelection = 0
	c.logsFilterModalDisplayMode = c.logsDisplayMode
	c.logsFilterModalMode = c.logsMatchMode
	c.logsFilterModalLevels = c.logsLevelFilters
}

// finishProcessLogFilterModal clears transient filter-modal editing state.
func (c *chatScreen) finishProcessLogFilterModal() {
	if c == nil {
		return
	}
	c.logsFilterModalActive = false
	c.logsFilterModalSelection = 0
	c.logsFilterModalDisplayMode = c.logsDisplayMode
	c.logsFilterModalMode = c.logsMatchMode
	c.logsFilterModalLevels = c.logsLevelFilters
}

// newExplorerSettingsModal builds explorer search/settings controls as a menu modal.
func (c *chatScreen) newExplorerSettingsModal(session *chatSession) *modal {
	if c == nil || session == nil || session.Explorer == nil {
		return nil
	}
	explorer := session.Explorer
	options := []modalOption{
		{Label: fmt.Sprintf("Search mode: %s", explorer.searchModeLabel()), Value: "explorer-settings:toggle:search-mode"},
		{Label: fmt.Sprintf("Graph scope: %s", explorer.graphScopeLabel()), Value: "explorer-settings:toggle:graph-scope"},
		{Label: fmt.Sprintf("Node type: %s", defaultExplorerValue(explorer.nodeType, "block")), Value: "explorer-settings:toggle:node-type"},
		{Label: fmt.Sprintf("Visibility mode: %s", explorer.effectiveVisibilityMode()), Value: "explorer-settings:toggle:visibility-mode"},
		{Label: fmt.Sprintf("Test mode: %s", explorer.effectiveTestMode()), Value: "explorer-settings:toggle:test-mode"},
		{Label: fmt.Sprintf("Internal mode: %s", explorer.effectiveInternalMode()), Value: "explorer-settings:toggle:internal-mode"},
		{Label: fmt.Sprintf("ID search mode: %s", explorer.effectiveIDSearchMode()), Value: "explorer-settings:toggle:id-search-mode"},
		{Label: fmt.Sprintf("Keyword summary: %s", explorer.keywordSummaryLabel()), Value: "explorer-settings:toggle:kw:summary"},
		{Label: fmt.Sprintf("Keyword docstring: %s", onOffLabel(explorer.keywordFields.Docstring)), Value: "explorer-settings:toggle:kw:docstring"},
		{Label: fmt.Sprintf("Keyword content: %s", onOffLabel(explorer.keywordFields.Content)), Value: "explorer-settings:toggle:kw:content"},
		{Label: fmt.Sprintf("Vector field: %s", explorer.vectorFieldLabel()), Value: "explorer-settings:toggle:vector-field"},
		{Label: fmt.Sprintf("Result limit: %d", explorer.limit), Value: "explorer-settings:toggle:limit"},
		{Label: fmt.Sprintf("Raw inspector: %s", onOffLabel(explorer.showRaw)), Value: "explorer-settings:toggle:raw"},
		{Label: "Done", Value: "explorer-settings:done"},
	}
	return newMenuModalWithSelection(
		"Explorer settings",
		[]string{"Switch graph scope and search mode without leaving the workspace.", "Summary and vector search use the pinned or selected artifact when one is required.", "Slash focuses the footer phrase input; structural browse stays on [ and ]."},
		options,
		modalIDExplorerSettings,
		explorer.settingsChoice,
	)
}

// handleExplorerSettingsChoice applies one explorer settings modal action.
func (c *chatScreen) handleExplorerSettingsChoice(msg modalResultMsg) tea.Cmd {
	session := c.activeExplorerSession()
	if c == nil || session == nil || session.Explorer == nil {
		return nil
	}
	if !msg.Confirmed {
		session.Explorer.settingsChoice = 0
		return nil
	}
	explorer := session.Explorer
	explorer.settingsChoice = msg.Selection
	var cmd tea.Cmd
	switch strings.TrimSpace(msg.Choice) {
	case "explorer-settings:done":
		return nil
	case "explorer-settings:toggle:search-mode":
		explorer.cycleSearchMode()
	case "explorer-settings:toggle:graph-scope":
		explorer.cycleGraphScope()
		cmd = tea.Batch(c.spinner.Tick, c.requestExplorerArtifacts(session))
	case "explorer-settings:toggle:node-type":
		explorer.cycleNodeType()
	case "explorer-settings:toggle:visibility-mode":
		explorer.cycleVisibilityMode()
	case "explorer-settings:toggle:test-mode":
		explorer.cycleTestMode()
	case "explorer-settings:toggle:internal-mode":
		explorer.cycleInternalMode()
	case "explorer-settings:toggle:id-search-mode":
		explorer.cycleIDSearchMode()
	case "explorer-settings:toggle:kw:summary":
		explorer.toggleKeywordField("summary")
	case "explorer-settings:toggle:kw:docstring":
		explorer.toggleKeywordField("docstring")
	case "explorer-settings:toggle:kw:content":
		explorer.toggleKeywordField("content")
	case "explorer-settings:toggle:vector-field":
		explorer.cycleVectorField()
	case "explorer-settings:toggle:limit":
		explorer.cycleLimit()
	case "explorer-settings:toggle:raw":
		explorer.toggleRaw()
		if cmd := c.maybeRequestSelectedExplorerNodeDetail(session); cmd != nil {
			c.syncComposerForSession(session)
			c.ensureViewportForSession(session)
			return cmd
		}
	default:
		return nil
	}
	c.syncComposerForSession(session)
	c.ensureViewportForSession(session)
	if msg.KeepOpen {
		if cmd == nil {
			return openModalCmd(c.newExplorerSettingsModal(session))
		}
		return tea.Batch(cmd, openModalCmd(c.newExplorerSettingsModal(session)))
	}
	return cmd
}

// newExplorerActionsModal builds context-aware drill-down and scope actions.
func (c *chatScreen) newExplorerActionsModal(session *chatSession) *modal {
	if c == nil || session == nil || session.Explorer == nil {
		return nil
	}
	explorer := session.Explorer
	options := []modalOption{
		{Label: "Refresh artifacts", Value: "explorer-action:artifacts"},
		{Label: fmt.Sprintf("Raw inspector: %s", onOffLabel(explorer.showRaw)), Value: "explorer-action:toggle:raw"},
	}
	if explorer.pinActive {
		options = append(options, modalOption{
			Label: fmt.Sprintf("Clear pinned artifact: %s", explorer.artifactPinLabel()),
			Value: "explorer-action:pin:clear",
		})
	}
	if explorer.listMode != graphExplorerListArtifacts {
		options = append(options, modalOption{Label: "Back to artifact browser", Value: "explorer-action:browse:artifacts"})
	}
	if item, ok := explorer.selectedArtifact(); ok {
		label := defaultExplorerValue(explorerHumanArtifactLabel(item.ArtifactRef, item.Branch), "<artifact>")
		options = append(options,
			modalOption{Label: fmt.Sprintf("Open artifact overview: %s", label), Value: "explorer-action:artifact:overview"},
			modalOption{Label: fmt.Sprintf("Pin artifact scope: %s", label), Value: "explorer-action:artifact:pin"},
		)
	}
	if item, ok := explorer.selectedNode(); ok {
		label := defaultExplorerValue(item.Title(), defaultExplorerValue(item.id, "<node>"))
		options = append(options,
			modalOption{Label: fmt.Sprintf("Open node detail: %s", label), Value: "explorer-action:node:full"},
			modalOption{Label: fmt.Sprintf("Find references: %s", label), Value: "explorer-action:node:refs"},
			modalOption{Label: fmt.Sprintf("Refs direction: %s", defaultExplorerValue(explorer.refsDirection, "inbound")), Value: "explorer-action:toggle:refs-direction"},
			modalOption{Label: fmt.Sprintf("Refs scope: %s", defaultExplorerValue(explorer.refsScope, "artifact")), Value: "explorer-action:toggle:refs-scope"},
			modalOption{Label: fmt.Sprintf("Traverse graph: %s", label), Value: "explorer-action:node:nav"},
			modalOption{Label: fmt.Sprintf("Traversal edge: %s", defaultExplorerValue(explorer.navEdge, "code.depends_on")), Value: "explorer-action:toggle:nav-edge"},
			modalOption{Label: fmt.Sprintf("Traversal direction: %s", defaultExplorerValue(explorer.navDirection, "outbound")), Value: "explorer-action:toggle:nav-direction"},
			modalOption{Label: fmt.Sprintf("Traversal scope: %s", defaultExplorerValue(explorer.navScope, "artifact")), Value: "explorer-action:toggle:nav-scope"},
			modalOption{Label: fmt.Sprintf("Traversal depth: %d", explorer.navDepth), Value: "explorer-action:toggle:nav-depth"},
			modalOption{Label: fmt.Sprintf("Open owning artifact: %s", defaultExplorerValue(item.artifactRef, "<artifact>")), Value: "explorer-action:node:artifact-overview"},
			modalOption{Label: fmt.Sprintf("Pin owning artifact: %s", defaultExplorerValue(item.artifactRef, "<artifact>")), Value: "explorer-action:node:pin"},
		)
	}
	return newMenuModalWithSelection(
		"Explorer actions",
		[]string{"Run drill-down actions from the selected row or tweak traversal defaults before executing."},
		options,
		modalIDExplorerActions,
		explorer.actionChoice,
	)
}

// handleExplorerActionChoice routes one explorer drill-down or toggle action.
func (c *chatScreen) handleExplorerActionChoice(msg modalResultMsg) tea.Cmd {
	session := c.activeExplorerSession()
	if c == nil || session == nil || session.Explorer == nil {
		return nil
	}
	explorer := session.Explorer
	if !msg.Confirmed {
		explorer.actionChoice = 0
		return nil
	}
	explorer.actionChoice = msg.Selection
	choice := strings.TrimSpace(msg.Choice)
	switch choice {
	case "explorer-action:artifacts":
		return tea.Batch(c.spinner.Tick, c.requestExplorerArtifacts(session))
	case "explorer-action:toggle:raw":
		explorer.toggleRaw()
		if cmd := c.maybeRequestSelectedExplorerNodeDetail(session); cmd != nil {
			return cmd
		}
	case "explorer-action:pin:clear":
		explorer.clearArtifactPin()
	case "explorer-action:browse:artifacts":
		explorer.listMode = graphExplorerListArtifacts
		explorer.rebuildList()
		explorer.refreshDetailFromSelection()
		c.setFocus(chatFocusExplorerList)
	case "explorer-action:artifact:overview":
		item, ok := explorer.selectedArtifact()
		if !ok {
			return nil
		}
		return tea.Batch(c.spinner.Tick, c.requestExplorerOverview(session, item))
	case "explorer-action:artifact:pin":
		item, ok := explorer.selectedArtifact()
		if !ok {
			return nil
		}
		explorer.pinArtifact(item)
	case "explorer-action:node:full":
		item, ok := explorer.selectedNode()
		if !ok {
			return nil
		}
		return c.openExplorerNodeDetail(session, item)
	case "explorer-action:node:refs":
		item, ok := explorer.selectedNode()
		if !ok {
			return nil
		}
		return tea.Batch(c.spinner.Tick, c.requestExplorerRefs(session, item))
	case "explorer-action:toggle:refs-direction":
		explorer.cycleRefsDirection()
	case "explorer-action:toggle:refs-scope":
		explorer.cycleRefsScope()
	case "explorer-action:node:nav":
		item, ok := explorer.selectedNode()
		if !ok {
			return nil
		}
		return tea.Batch(c.spinner.Tick, c.requestExplorerNav(session, item))
	case "explorer-action:toggle:nav-edge":
		explorer.cycleNavEdge()
	case "explorer-action:toggle:nav-direction":
		explorer.cycleNavDirection()
	case "explorer-action:toggle:nav-scope":
		explorer.cycleNavScope()
	case "explorer-action:toggle:nav-depth":
		explorer.cycleNavDepth()
	case "explorer-action:node:artifact-overview":
		item, ok := explorer.selectedNode()
		if !ok {
			return nil
		}
		return tea.Batch(c.spinner.Tick, c.requestExplorerOverview(session, explorerArtifactFromNode(item)))
	case "explorer-action:node:pin":
		item, ok := explorer.selectedNode()
		if !ok {
			return nil
		}
		explorer.pinArtifact(explorerArtifactFromNode(item))
	default:
		return nil
	}
	c.syncComposerForSession(session)
	c.ensureViewportForSession(session)
	return openModalCmd(c.newExplorerActionsModal(session))
}

// handleProcessLogFilterChoice applies one process log filter modal action.
func (c *chatScreen) handleProcessLogFilterChoice(msg modalResultMsg) tea.Cmd {
	if c == nil {
		return nil
	}
	if !c.logsFilterModalActive {
		c.beginProcessLogFilterModal()
	}
	if !msg.Confirmed {
		c.finishProcessLogFilterModal()
		return nil
	}
	choice := strings.TrimSpace(msg.Choice)
	switch choice {
	case "logs-filter:apply":
		c.logsDisplayMode = c.logsFilterModalDisplayMode
		c.logsMatchMode = c.logsFilterModalMode
		c.logsLevelFilters = c.logsFilterModalLevels
		c.logsCopyStatus = ""
		c.applyProcessLogFilter(c.logView.AtBottom())
		c.finishProcessLogFilterModal()
		return nil
	case "logs-filter:toggle:display":
		if c.logsFilterModalDisplayMode == processLogDisplayCompact {
			c.logsFilterModalDisplayMode = processLogDisplayRaw
		} else {
			c.logsFilterModalDisplayMode = processLogDisplayCompact
		}
	case "logs-filter:toggle:mode":
		if c.logsFilterModalMode == processLogMatchFuzzy {
			c.logsFilterModalMode = processLogMatchSubstring
		} else {
			c.logsFilterModalMode = processLogMatchFuzzy
		}
	case "logs-filter:toggle:info":
		c.logsFilterModalLevels.ShowInfo = !c.logsFilterModalLevels.ShowInfo
	case "logs-filter:toggle:warn":
		c.logsFilterModalLevels.ShowWarn = !c.logsFilterModalLevels.ShowWarn
	case "logs-filter:toggle:error":
		c.logsFilterModalLevels.ShowError = !c.logsFilterModalLevels.ShowError
	case "logs-filter:toggle:debug":
		c.logsFilterModalLevels.ShowDebug = !c.logsFilterModalLevels.ShowDebug
	case "logs-filter:toggle:fatal":
		c.logsFilterModalLevels.ShowFatal = !c.logsFilterModalLevels.ShowFatal
	case "logs-filter:toggle:other":
		c.logsFilterModalLevels.ShowOther = !c.logsFilterModalLevels.ShowOther
	case "logs-filter:inspect-line":
		c.logsFilterModalSelection = msg.Selection
		return c.openProcessLogLinePicker()
	case "logs-filter:reset":
		c.logsFilterModalDisplayMode = processLogDisplayCompact
		c.logsFilterModalMode = processLogMatchSubstring
		c.logsFilterModalLevels = defaultProcessLogLevelFilters()
	default:
		c.finishProcessLogFilterModal()
		return nil
	}
	c.logsFilterModalSelection = msg.Selection + 1
	if c.logsFilterModalSelection < 0 {
		c.logsFilterModalSelection = 0
	}
	if c.logsFilterModalSelection >= 10 {
		c.logsFilterModalSelection = 9
	}
	return openModalCmd(c.newProcessLogFilterSettingsModal())
}

// openProcessLogLinePicker opens a filterable modal for selecting one raw log line to inspect.
func (c *chatScreen) openProcessLogLinePicker() tea.Cmd {
	if c == nil {
		return nil
	}
	if len(c.filteredRawProcessLogLines) == 0 {
		return openModalCmd(newErrorModal("No log lines", []string{"There are no currently filtered log lines to inspect.", "", "Press esc to return to log settings."}, modalIDProcessLogLineDetail))
	}
	return openModalCmd(c.newProcessLogLinePickerModal())
}

// newProcessLogLinePickerModal builds a filterable menu of currently visible raw process log lines.
func (c *chatScreen) newProcessLogLinePickerModal() *modal {
	if c == nil {
		return nil
	}
	options := make([]modalOption, 0, len(c.filteredRawProcessLogLines))
	for idx, line := range c.filteredRawProcessLogLines {
		label := ansi.Strip(compactProcessLogLine(line))
		options = append(options, modalOption{
			Label: fmt.Sprintf("%d. %s", idx+1, label),
			Value: fmt.Sprintf("process-log-line:%d", idx),
		})
	}
	return newFilterMenuModal(
		"Inspect full log line",
		[]string{"Select one currently visible log line to open it as wrapped raw text."},
		options,
		modalIDProcessLogLinePicker,
	)
}

// newProcessLogLineDetailModal builds a wrapped raw-line modal for one selected process log line.
func (c *chatScreen) newProcessLogLineDetailModal(line string) *modal {
	wrapWidth := c.chatInnerWidth() - 8
	if wrapWidth < 48 {
		wrapWidth = 48
	}
	body := wrapProcessLogLine(line, wrapWidth)
	body = append(body, "", "Press esc to return to the line picker.")
	return newErrorModal("Full log line", body, modalIDProcessLogLineDetail)
}

// wrapProcessLogLine wraps one raw log line to a stable width for modal display.
func wrapProcessLogLine(line string, width int) []string {
	line = strings.TrimSpace(line)
	if line == "" {
		return []string{""}
	}
	if width < 16 {
		width = 16
	}
	wrapped := ansi.Wordwrap(line, width, "")
	lines := strings.Split(wrapped, "\n")
	for idx := range lines {
		lines[idx] = strings.TrimRight(lines[idx], " ")
	}
	return lines
}

// onOffLabel formats one boolean toggle as a stable modal label value.
func onOffLabel(enabled bool) string {
	if enabled {
		return "on"
	}
	return "off"
}

// newManageRootModal opens the top-level manage selector.
func (c *chatScreen) newManageRootModal() *modal {
	return newMenuModal(
		"Manage",
		[]string{"Choose a workspace management target."},
		[]modalOption{
			{Label: "Manage chats", Value: "manage-root:chats"},
			{Label: "Manage processes", Value: "manage-root:processes"},
		},
		"manage-root",
	)
}

// newManageChatsModal builds chat-specific management actions.
func (c *chatScreen) newManageChatsModal() *modal {
	options := []modalOption{
		{Label: "Open graph explorer", Value: "manage:chat:new:graph-explorer"},
		{Label: "Create chat: Graph (defaults)", Value: "manage:chat:new:graph-default"},
		{Label: "Create chat: Graph (custom)", Value: "manage:chat:new:graph-custom"},
		{Label: "Create chat: Getting started", Value: "manage:chat:new:getting-started"},
	}
	for _, item := range c.chatList.Items() {
		chat, ok := item.(chatListItem)
		if !ok || strings.TrimSpace(chat.id) == "" {
			continue
		}
		options = append(options, modalOption{
			Label: fmt.Sprintf("Open chat: %s", chat.title),
			Value: "manage:chat:view:" + chat.id,
		})
		session := c.store.sessionByID(chat.id)
		if session != nil && session.Kind == chatKindGraphExplorer {
			continue
		}
		options = append(options, modalOption{
			Label: fmt.Sprintf("Close chat: %s", chat.title),
			Value: "manage:chat:close:" + chat.id,
		})
	}
	if len(c.chatList.Items()) == 0 {
		options = append(options, modalOption{Label: "No existing chats yet", Value: "manage:none"})
	}
	return newMenuModal(
		"Manage chats",
		[]string{"Create or manage chats.", "Close actions require confirmation."},
		options,
		"manage-chats",
	)
}

// newManageProcessesModal builds process-specific management actions.
func (c *chatScreen) newManageProcessesModal() *modal {
	options := []modalOption{}
	for _, item := range c.procList.Items() {
		process, ok := item.(processListItem)
		if !ok || strings.TrimSpace(process.id) == "" {
			continue
		}
		options = append(options, modalOption{
			Label: fmt.Sprintf("View logs: %s", process.title),
			Value: "manage:proc:view:" + process.kind + ":" + process.id,
		})
		switch processRowActionForItem(process) {
		case processRowActionStop:
			options = append(options, modalOption{
				Label: fmt.Sprintf("Stop process: %s", process.title),
				Value: "manage:proc:stop:" + process.kind + ":" + process.id,
			})
		case processRowActionDismiss:
			options = append(options, modalOption{
				Label: fmt.Sprintf("Dismiss process: %s", process.title),
				Value: "manage:proc:dismiss:" + process.kind + ":" + process.id,
			})
		}
	}
	if len(options) == 0 {
		options = append(options, modalOption{Label: "No processes", Value: "manage:none"})
	}
	return newMenuModal(
		"Manage processes",
		[]string{"Select a process action.", "Stop and dismiss actions require confirmation."},
		options,
		"manage-processes",
	)
}

// newQuickActionModalCmd builds one-shot close/stop/dismiss confirmation for the selected item.
func (c *chatScreen) newQuickActionModalCmd() tea.Cmd {
	if c.focus == chatFocusProcesses || c.view == workspaceViewProcessLogs {
		item, ok := c.procList.SelectedItem().(processListItem)
		if !ok || strings.TrimSpace(item.id) == "" {
			return nil
		}
		switch processRowActionForItem(item) {
		case processRowActionStop:
			return openModalCmd(newConfirmModal(
				"Stop process?",
				[]string{fmt.Sprintf("Stop %s now?", item.title)},
				"Stop",
				"Cancel",
				"confirm:proc:stop:"+item.kind+":"+item.id,
			))
		case processRowActionDismiss:
			return openModalCmd(newConfirmModal(
				"Dismiss process?",
				[]string{fmt.Sprintf("Dismiss %s from this list?", item.title)},
				"Dismiss",
				"Cancel",
				"confirm:proc:dismiss:"+item.kind+":"+item.id,
			))
		default:
			return nil
		}
	}
	item, ok := c.chatList.SelectedItem().(chatListItem)
	if !ok || strings.TrimSpace(item.id) == "" {
		if active := c.store.activeSession(); active != nil && strings.TrimSpace(active.ID) != "" {
			item = chatListItem{id: active.ID, title: active.Title}
		} else {
			return nil
		}
	}
	label := strings.TrimSpace(item.title)
	if label == "" {
		label = item.id
	}
	if session := c.store.sessionByID(item.id); session != nil && session.Kind == chatKindGraphExplorer {
		return nil
	}
	return openModalCmd(newConfirmModal(
		"Close chat?",
		[]string{fmt.Sprintf("Close %s?", label)},
		"Close",
		"Cancel",
		"confirm:chat:close:"+item.id,
	))
}

// handleModalResult handles workspace modal actions routed by App.
func (c *chatScreen) handleModalResult(msg modalResultMsg) tea.Cmd {
	if c == nil {
		return nil
	}
	id := strings.TrimSpace(msg.ID)
	switch {
	case id == modalIDLogsFilterSettings:
		return c.handleProcessLogFilterChoice(msg)
	case id == modalIDExplorerSettings:
		return c.handleExplorerSettingsChoice(msg)
	case id == modalIDExplorerActions:
		return c.handleExplorerActionChoice(msg)
	case id == modalIDProcessLogLinePicker:
		if !msg.Confirmed {
			return openModalCmd(c.newProcessLogFilterSettingsModal())
		}
		choice := strings.TrimSpace(msg.Choice)
		if !strings.HasPrefix(choice, "process-log-line:") {
			return openModalCmd(c.newProcessLogFilterSettingsModal())
		}
		indexValue := strings.TrimSpace(strings.TrimPrefix(choice, "process-log-line:"))
		index, err := strconv.Atoi(indexValue)
		if err != nil || index < 0 || index >= len(c.filteredRawProcessLogLines) {
			return openModalCmd(newErrorModal("Unable to open log line", []string{"The selected log line is no longer available."}, modalIDProcessLogLineDetail))
		}
		return openModalCmd(c.newProcessLogLineDetailModal(c.filteredRawProcessLogLines[index]))
	case id == modalIDProcessLogLineDetail:
		if len(c.filteredRawProcessLogLines) == 0 {
			return openModalCmd(c.newProcessLogFilterSettingsModal())
		}
		return openModalCmd(c.newProcessLogLinePickerModal())
	case id == "manage-root":
		if !msg.Confirmed {
			return nil
		}
		switch strings.TrimSpace(msg.Choice) {
		case "manage-root:chats":
			return openModalCmd(c.newManageChatsModal())
		case "manage-root:processes":
			return openModalCmd(c.newManageProcessesModal())
		default:
			return nil
		}
	case id == "manage-chats", id == "manage-processes":
		if !msg.Confirmed {
			return nil
		}
		return c.handleManageChoice(strings.TrimSpace(msg.Choice))
	case strings.HasPrefix(id, "confirm:chat:close:"):
		if !msg.Confirmed {
			return nil
		}
		chatID := strings.TrimSpace(strings.TrimPrefix(id, "confirm:chat:close:"))
		c.closeChatByID(chatID)
		return nil
	case strings.HasPrefix(id, "confirm:proc:stop:"):
		if !msg.Confirmed {
			return nil
		}
		payload := strings.TrimSpace(strings.TrimPrefix(id, "confirm:proc:stop:"))
		kind, procID, ok := parseProcessKindID(payload)
		if !ok {
			return nil
		}
		return c.stopProcess(kind, procID)
	case strings.HasPrefix(id, "confirm:proc:dismiss:"):
		if !msg.Confirmed {
			return nil
		}
		payload := strings.TrimSpace(strings.TrimPrefix(id, "confirm:proc:dismiss:"))
		kind, procID, ok := parseProcessKindID(payload)
		if !ok {
			return nil
		}
		return c.dismissProcess(kind, procID)
	default:
		return nil
	}
}

// handleManageChoice routes one manage modal choice.
func (c *chatScreen) handleManageChoice(choice string) tea.Cmd {
	choice = strings.TrimSpace(choice)
	if choice == "" {
		return nil
	}
	if choice == "manage:none" {
		return nil
	}
	switch {
	case strings.HasPrefix(choice, "manage:chat:"):
		rest := strings.TrimSpace(strings.TrimPrefix(choice, "manage:chat:"))
		parts := strings.SplitN(rest, ":", 2)
		if len(parts) != 2 {
			return nil
		}
		action := strings.TrimSpace(parts[0])
		id := strings.TrimSpace(parts[1])
		if action == "" || id == "" {
			return nil
		}
		switch action {
		case "new":
			switch id {
			case "graph-explorer":
				return createWorkspaceChatCmd(chatKindGraphExplorer, false)
			case "graph-default":
				return createWorkspaceChatCmd(chatKindGraph, false)
			case "graph-custom":
				return createWorkspaceChatCmd(chatKindGraph, true)
			case "getting-started":
				return createWorkspaceChatCmd(chatKindGettingStarted, false)
			default:
				return nil
			}
		case "view":
			if c.store != nil {
				c.store.setActiveByID(id)
			}
			c.activateConversation()
			c.ensureViewport()
			return nil
		case "close":
			if session := c.store.sessionByID(id); session != nil && session.Kind == chatKindGraphExplorer {
				return nil
			}
			return openModalCmd(newConfirmModal(
				"Close chat?",
				[]string{fmt.Sprintf("Close chat %s?", id)},
				"Close",
				"Cancel",
				"confirm:chat:close:"+id,
			))
		}
	case strings.HasPrefix(choice, "manage:proc:"):
		rest := strings.TrimSpace(strings.TrimPrefix(choice, "manage:proc:"))
		parts := strings.SplitN(rest, ":", 3)
		if len(parts) != 3 {
			return nil
		}
		action := strings.TrimSpace(parts[0])
		kind := strings.TrimSpace(parts[1])
		id := strings.TrimSpace(parts[2])
		if action == "" || kind == "" || id == "" {
			return nil
		}
		switch action {
		case "view":
			c.selectProcess(kind, id)
			return nil
		case "stop":
			return openModalCmd(newConfirmModal(
				"Stop process?",
				[]string{fmt.Sprintf("Stop %s %s?", kind, id)},
				"Stop",
				"Cancel",
				"confirm:proc:stop:"+kind+":"+id,
			))
		case "dismiss":
			return openModalCmd(newConfirmModal(
				"Dismiss process?",
				[]string{fmt.Sprintf("Dismiss %s %s from this list?", kind, id)},
				"Dismiss",
				"Cancel",
				"confirm:proc:dismiss:"+kind+":"+id,
			))
		}
	}
	return nil
}

// parseProcessKindID splits one "{kind}:{id}" payload while preserving colons in IDs.
func parseProcessKindID(payload string) (string, string, bool) {
	parts := strings.SplitN(strings.TrimSpace(payload), ":", 2)
	if len(parts) != 2 {
		return "", "", false
	}
	kind := strings.TrimSpace(parts[0])
	id := strings.TrimSpace(parts[1])
	if kind == "" || id == "" {
		return "", "", false
	}
	return kind, id, true
}

// closeChatByID removes one chat session by ID.
func (c *chatScreen) closeChatByID(chatID string) {
	if c == nil || c.store == nil {
		return
	}
	chatID = strings.TrimSpace(chatID)
	if chatID == "" {
		return
	}
	for index, session := range c.store.sessions {
		if session == nil || strings.TrimSpace(session.ID) != chatID {
			continue
		}
		if session.Kind == chatKindGraphExplorer {
			return
		}
		c.store.sessions = append(c.store.sessions[:index], c.store.sessions[index+1:]...)
		if len(c.store.sessions) == 0 {
			c.store.active = -1
		} else if c.store.active >= len(c.store.sessions) {
			c.store.active = len(c.store.sessions) - 1
		} else if c.store.active > index {
			c.store.active--
		}
		break
	}
	c.syncLists()
	c.syncComposerForActiveSession()
	c.ensureViewport()
}

// stopProcess stops a selected process and refreshes process list state.
func (c *chatScreen) stopProcess(kind string, id string) tea.Cmd {
	return c.runProcessAction(processRowActionStop, kind, id)
}

// dismissProcess removes a terminal process row from process management.
func (c *chatScreen) dismissProcess(kind string, id string) tea.Cmd {
	return c.runProcessAction(processRowActionDismiss, kind, id)
}

// runProcessAction executes one process-management service call asynchronously.
func (c *chatScreen) runProcessAction(action processRowAction, kind string, id string) tea.Cmd {
	if c == nil || c.service == nil {
		return nil
	}
	action = processRowAction(strings.TrimSpace(strings.ToLower(string(action))))
	kind = strings.TrimSpace(kind)
	id = strings.TrimSpace(id)
	if action == processRowActionNone || kind == "" || id == "" {
		return nil
	}
	service := c.service
	return func() tea.Msg {
		ctx, cancel := context.WithTimeout(context.Background(), processActionTimeout)
		defer cancel()
		var err error
		switch action {
		case processRowActionStop:
			switch kind {
			case "mcp":
				err = service.StopMCP(ctx, id)
			case "ingest":
				err = service.StopInspect(ctx, id)
			default:
				err = fmt.Errorf("unknown process kind %q", kind)
			}
		case processRowActionDismiss:
			switch kind {
			case "mcp":
				err = service.DismissMCP(ctx, id)
			case "ingest":
				err = service.DismissInspect(ctx, id)
			default:
				err = fmt.Errorf("unknown process kind %q", kind)
			}
		default:
			err = fmt.Errorf("unknown process action %q", action)
		}
		return processActionResultMsg{
			Action: action,
			Kind:   kind,
			ID:     id,
			Err:    err,
		}
	}
}

// handleProcessActionResult updates list state and surfaces process-action errors.
func (c *chatScreen) handleProcessActionResult(msg processActionResultMsg) tea.Cmd {
	if c == nil {
		return nil
	}
	c.syncProcessList()
	if msg.Err == nil {
		return nil
	}
	switch msg.Action {
	case processRowActionStop:
		return openModalCmd(newErrorModal("Stop failed", []string{msg.Err.Error()}, "stop-process"))
	case processRowActionDismiss:
		return openModalCmd(newErrorModal("Dismiss failed", []string{msg.Err.Error()}, "dismiss-process"))
	default:
		return openModalCmd(newErrorModal("Process action failed", []string{msg.Err.Error()}, "process-action"))
	}
}

// explorerSessionForBackgroundRefresh returns the singleton explorer session even when another chat is active.
func (c *chatScreen) explorerSessionForBackgroundRefresh() *chatSession {
	if c == nil || c.store == nil {
		return nil
	}
	return c.store.sessionByKind(chatKindGraphExplorer)
}

// pollInspectCompletionForExplorerRefresh detects ingest/update runs that just transitioned into a terminal state.
func (c *chatScreen) pollInspectCompletionForExplorerRefresh() bool {
	if c == nil || c.service == nil {
		return false
	}
	session := c.explorerSessionForBackgroundRefresh()
	if session == nil {
		return false
	}
	nextStates := make(map[string]inspectRefreshState)
	refresh := false
	for _, instance := range c.service.InspectInstances() {
		id := strings.TrimSpace(instance.ID)
		if id == "" {
			continue
		}
		current := inspectRefreshState{
			State:       inspectStateValue(instance),
			ArtifactRef: strings.TrimSpace(instance.ArtifactRef),
		}
		nextStates[id] = current
		if !inspectStateIsTerminal(current.State) {
			continue
		}
		if prev, ok := c.inspectStates[id]; ok {
			if prev.State == current.State && prev.ArtifactRef == current.ArtifactRef {
				continue
			}
		}
		if explorerRefreshMatchesArtifact(session, current.ArtifactRef) {
			refresh = true
		}
	}
	c.inspectStates = nextStates
	return refresh
}

func explorerRefreshMatchesArtifact(session *chatSession, artifactRef string) bool {
	if session == nil || session.Explorer == nil {
		return false
	}
	artifactRef = strings.TrimSpace(artifactRef)
	if artifactRef == "" || session.Explorer.listMode == graphExplorerListArtifacts {
		return true
	}
	currentArtifactRef := strings.TrimSpace(session.Explorer.currentArtifactRef())
	if currentArtifactRef == "" {
		return true
	}
	currentID, currentBranch := splitExplorerArtifactIdentity(currentArtifactRef)
	nextID, nextBranch := splitExplorerArtifactIdentity(artifactRef)
	if currentID == "" || nextID == "" {
		return currentArtifactRef == artifactRef
	}
	if currentID != nextID {
		return false
	}
	return currentBranch == "" || nextBranch == "" || currentBranch == nextBranch
}

func splitExplorerArtifactIdentity(value string) (string, string) {
	value = strings.TrimSpace(value)
	if value == "" {
		return "", ""
	}
	id, branch, found := strings.Cut(value, "@")
	if !found {
		return strings.TrimSpace(id), ""
	}
	return strings.TrimSpace(id), strings.TrimSpace(branch)
}

// inspectStateValue returns one normalized inspect lifecycle state for transition tracking.
func inspectStateValue(instance InspectInstance) string {
	state := strings.TrimSpace(strings.ToLower(instance.State))
	if state != "" {
		return state
	}
	status := strings.TrimSpace(strings.ToLower(instance.Status))
	if idx := strings.Index(status, "•"); idx >= 0 {
		status = strings.TrimSpace(status[:idx])
	}
	return status
}

// inspectStateIsTerminal reports whether one inspect lifecycle state should trigger explorer refresh.
func inspectStateIsTerminal(state string) bool {
	switch strings.TrimSpace(strings.ToLower(state)) {
	case "completed", "error", "failed", "stopped":
		return true
	default:
		return false
	}
}

// beginExplorerRequest marks one explorer service operation as pending.
func (c *chatScreen) beginExplorerRequest(session *chatSession, label string) {
	if c == nil || session == nil {
		return
	}
	session.ExplorerRequestSeq++
	session.ExplorerPendingRequestID = session.ExplorerRequestSeq
	session.Pending = true
	session.PendingStatus = strings.TrimSpace(label)
	session.PendingSteps = nil
	session.PendingTrace = nil
	session.PendingStreamed = false
	session.PendingProgressLive = false
	if session.Explorer != nil {
		c.logInfo(
			"tui explorer request started",
			"session_id", session.ID,
			"request_id", session.ExplorerPendingRequestID,
			"label", strings.TrimSpace(label),
			"graph_ref", strings.TrimSpace(session.Explorer.activeGraphRef),
			"search_mode", session.Explorer.searchMode.String(),
			"list_mode", string(session.Explorer.listMode),
			"artifact_ref", strings.TrimSpace(session.Explorer.artifactPin.ArtifactRef),
			"branch", strings.TrimSpace(session.Explorer.artifactPin.Branch),
		)
	} else {
		c.logInfo("tui explorer request started", "session_id", session.ID, "label", strings.TrimSpace(label))
	}
	c.syncChatList()
}

// handleExplorerResponse applies one typed explorer response to the active session.
func (c *chatScreen) handleExplorerResponse(msg explorerResponseMsg) tea.Cmd {
	if c == nil || c.store == nil {
		return nil
	}
	session := c.store.sessionByID(msg.SessionID)
	if session == nil || session.Explorer == nil {
		return nil
	}
	isRefreshResponse := msg.RequestID != 0 && msg.RequestID == session.ExplorerRefreshRequestID
	defer func() {
		if isRefreshResponse {
			session.ExplorerRefreshInPlace = false
			session.ExplorerRefreshRequestID = 0
		}
	}()
	if msg.RequestID != 0 && msg.RequestID <= session.ExplorerLastAppliedRequestID {
		c.logWarn(
			"tui explorer response dropped as stale",
			"session_id", msg.SessionID,
			"request_id", msg.RequestID,
			"last_applied_request_id", session.ExplorerLastAppliedRequestID,
			"kind", string(msg.Kind),
		)
		return nil
	}
	if msg.RequestID != 0 && session.ExplorerPendingRequestID != 0 && msg.RequestID != session.ExplorerPendingRequestID {
		if msg.RequestID == session.ExplorerRefreshRequestID {
			session.ExplorerRefreshQueued = true
			session.ExplorerRefreshInPlace = false
			session.ExplorerRefreshRequestID = 0
		}
		c.logWarn(
			"tui explorer response dropped as stale",
			"session_id", msg.SessionID,
			"request_id", msg.RequestID,
			"pending_request_id", session.ExplorerPendingRequestID,
			"kind", string(msg.Kind),
		)
		return nil
	}
	session.ExplorerPendingRequestID = 0
	session.Pending = false
	session.PendingStatus = ""
	session.PendingSteps = nil
	session.PendingTrace = nil
	session.PendingStreamed = false
	session.PendingProgressLive = false
	if msg.RequestID != 0 {
		session.ExplorerLastAppliedRequestID = msg.RequestID
	}
	c.syncChatList()
	if msg.Err != nil {
		session.Explorer.refreshDescendRepoRoot = false
		c.logError("tui explorer request failed", "session_id", msg.SessionID, "kind", string(msg.Kind), "err", msg.Err)
		if isRefreshResponse {
			return nil
		}
		return openModalCmd(newErrorModal("Explorer request failed", []string{msg.Err.Error()}, "explorer-request"))
	}
	switch msg.Kind {
	case explorerResponseArtifacts:
		session.Explorer.setArtifacts(msg.Artifacts)
		c.logInfo("tui explorer request completed", "session_id", msg.SessionID, "kind", string(msg.Kind), "artifact_count", len(msg.Artifacts.Artifacts), "graph_refs", msg.Artifacts.GraphRefs)
	case explorerResponseSearch:
		session.Explorer.setSearchResults(msg.Search)
		c.logInfo("tui explorer request completed", "session_id", msg.SessionID, "kind", string(msg.Kind), "result_count", len(msg.Search.Results), "graph_refs", msg.Search.GraphRefs, "query_len", len(strings.TrimSpace(session.Explorer.lastQuery)))
		if cmd := c.maybeRequestSelectedExplorerNodeDetail(session); cmd != nil {
			c.syncComposerForSession(session)
			c.ensureViewportForSession(session)
			c.logExplorerLayout("response-"+string(msg.Kind), session, "")
			return cmd
		}
	case explorerResponseOverview:
		savedDetailOffset := session.Explorer.preferredDetailOffset
		hadSavedDetailOffset := session.Explorer.hasPreferredDetailOffset
		savedSelectionKey := strings.TrimSpace(session.Explorer.preferredSelectionKey)
		session.Explorer.setOverview(msg.Overview)
		if isRefreshResponse && savedSelectionKey != "" {
			session.Explorer.setPreferredSelectionKey(savedSelectionKey)
		}
		didDescendRepoRoot := false
		if session.Explorer.refreshDescendRepoRoot {
			session.Explorer.refreshDescendRepoRoot = false
			if isRefreshResponse && hadSavedDetailOffset {
				session.Explorer.setPreferredDetailOffset(savedDetailOffset, savedSelectionKey)
			}
			didDescendRepoRoot = session.Explorer.descendRepoRoot()
		}
		if isRefreshResponse && hadSavedDetailOffset && !didDescendRepoRoot {
			session.Explorer.setPreferredDetailOffset(savedDetailOffset, session.Explorer.currentSelectionKey())
			session.Explorer.refreshDetailFromSelection()
		}
		if !isRefreshResponse && session.Explorer.listMode == graphExplorerListStructure {
			c.setFocus(chatFocusExplorerList)
		} else if !isRefreshResponse {
			c.setFocus(chatFocusExplorerDetail)
		}
		c.logInfo("tui explorer request completed", "session_id", msg.SessionID, "kind", string(msg.Kind), "artifact_ref", strings.TrimSpace(msg.Overview.ArtifactRef), "branch", strings.TrimSpace(msg.Overview.Branch), "payload_bytes", len(msg.Overview.Response))
		if cmd := c.maybeRequestSelectedExplorerNodeDetail(session); cmd != nil {
			c.syncComposerForSession(session)
			c.ensureViewportForSession(session)
			c.logExplorerLayout("response-"+string(msg.Kind), session, "")
			return cmd
		}
	case explorerResponseNodeFull:
		session.Explorer.setNodeFull(msg.NodeFull)
		if msg.NodeFullFocusDetail {
			c.setFocus(chatFocusExplorerDetail)
		}
		c.logInfo("tui explorer request completed", "session_id", msg.SessionID, "kind", string(msg.Kind), "node_id", strings.TrimSpace(msg.NodeFull.NodeID), "artifact_ref", strings.TrimSpace(msg.NodeFull.ArtifactRef), "payload_bytes", len(msg.NodeFull.Response))
	case explorerResponseRefs:
		session.Explorer.setReferences(msg.Refs, msg.RefsContext)
		if !isRefreshResponse {
			c.setFocus(chatFocusExplorerList)
		}
		c.logInfo("tui explorer request completed", "session_id", msg.SessionID, "kind", string(msg.Kind), "node_id", strings.TrimSpace(msg.Refs.NodeID), "result_count", len(msg.Refs.Results), "duplicates", msg.Refs.Dedupe.Duplicates)
		if cmd := c.maybeRequestSelectedExplorerNodeDetail(session); cmd != nil {
			c.syncComposerForSession(session)
			c.ensureViewportForSession(session)
			c.logExplorerLayout("response-"+string(msg.Kind), session, "")
			return cmd
		}
	case explorerResponseNav:
		root := msg.NavContext
		if strings.TrimSpace(root.id) == "" {
			root = graphExplorerNodeItem{
				graphRef:    strings.TrimSpace(msg.Nav.GraphRef),
				id:          strings.TrimSpace(msg.Nav.NodeID),
				artifactRef: strings.TrimSpace(msg.Nav.ArtifactRef),
				branch:      strings.TrimSpace(msg.Nav.Branch),
			}
		}
		session.Explorer.enterGraphNavigation(msg.Nav, root)
		if !isRefreshResponse {
			c.setFocus(chatFocusExplorerList)
		}
		c.logInfo(
			"tui explorer request completed",
			"session_id", msg.SessionID,
			"kind", string(msg.Kind),
			"node_id", strings.TrimSpace(msg.Nav.NodeID),
			"result_count_raw", len(msg.Nav.Results),
			"result_count_frontier", len(session.Explorer.navigationFrontier()),
			"depth", msg.Nav.Depth,
			"edge", strings.TrimSpace(msg.Nav.Edge),
			"direction", strings.TrimSpace(msg.Nav.Direction),
		)
		if cmd := c.maybeRequestSelectedExplorerNodeDetail(session); cmd != nil {
			c.syncComposerForSession(session)
			c.ensureViewportForSession(session)
			c.logExplorerLayout("response-"+string(msg.Kind), session, "")
			return cmd
		}
	case explorerResponseStructure:
		session.Explorer.setStructureNavigation(
			msg.Structure,
			msg.StructureDirection,
			msg.StructureContext,
			msg.StructurePreserveHistory || isRefreshResponse,
		)
		if !isRefreshResponse {
			c.setFocus(chatFocusExplorerList)
		}
		c.logInfo("tui explorer request completed", "session_id", msg.SessionID, "kind", string(msg.Kind), "node_id", strings.TrimSpace(msg.Structure.NodeID), "result_count", len(msg.Structure.Results), "direction", strings.TrimSpace(msg.StructureDirection))
		if cmd := c.maybeRequestSelectedExplorerNodeDetail(session); cmd != nil {
			c.syncComposerForSession(session)
			c.ensureViewportForSession(session)
			c.logExplorerLayout("response-"+string(msg.Kind), session, "")
			return cmd
		}
	}
	c.syncComposerForSession(session)
	c.ensureViewportForSession(session)
	c.logExplorerLayout("response-"+string(msg.Kind), session, "")
	return nil
}

// requestExplorerArtifacts reloads artifact rows for the active graph scope.
func (c *chatScreen) requestExplorerArtifacts(session *chatSession) tea.Cmd {
	if c == nil || c.service == nil || session == nil || session.Explorer == nil {
		return nil
	}
	req := ArtifactListRequest{
		GraphRefs: session.Explorer.graphScopeRefs(),
		Limit:     max(session.Explorer.limit*4, 50),
	}
	c.beginExplorerRequest(session, "Loading artifacts...")
	requestID := session.ExplorerPendingRequestID
	return func() tea.Msg {
		response, err := c.service.ArtifactList(context.Background(), req)
		return explorerResponseMsg{SessionID: session.ID, RequestID: requestID, Kind: explorerResponseArtifacts, Artifacts: response, Err: err}
	}
}

// requestExplorerRefresh reloads the current explorer dataset in place without moving focus or selection.
func (c *chatScreen) requestExplorerRefresh(session *chatSession) tea.Cmd {
	if c == nil || session == nil || session.Explorer == nil || session.Pending {
		return nil
	}
	explorer := session.Explorer
	explorer.setPreferredSelectionKey(selectedExplorerSelectionKey(session))
	explorer.setPreferredDetailOffset(explorer.detail.YOffset, explorer.currentSelectionKey())
	explorer.refreshDescendRepoRoot = false
	session.ExplorerRefreshInPlace = true
	session.ExplorerRefreshRequestID = 0
	session.ExplorerRefreshQueued = false
	var cmd tea.Cmd
	switch explorer.listMode {
	case graphExplorerListArtifacts:
		cmd = c.requestExplorerArtifacts(session)
	case graphExplorerListStructure:
		if explorer.structureContext != nil {
			if explorer.metadataRowSelected(*explorer.structureContext) {
				explorer.refreshDescendRepoRoot = true
				cmd = c.requestExplorerOverview(session, explorer.structureRoot)
				break
			}
			cmd = c.requestExplorerStructureNav(session, *explorer.structureContext, "outbound", false)
			break
		}
		cmd = c.requestExplorerOverview(session, explorer.structureRoot)
	case graphExplorerListSearch:
		req, err := explorer.searchRequest(explorer.lastQuery)
		if err != nil {
			session.ExplorerRefreshInPlace = false
			return nil
		}
		c.beginExplorerRequest(session, "Refreshing explorer...")
		cmd = tea.Batch(c.spinner.Tick, c.requestExplorerSearch(session.ID, req))
	case graphExplorerListReferences:
		if explorer.referencesRoot != nil {
			cmd = c.requestExplorerRefs(session, *explorer.referencesRoot)
			break
		}
		if item, ok := explorer.selectedNode(); ok {
			cmd = c.requestExplorerRefs(session, item)
			break
		}
		session.ExplorerRefreshInPlace = false
		return nil
	case graphExplorerListNavigation:
		root, ok := currentExplorerGraphTarget(session)
		if !ok {
			session.ExplorerRefreshInPlace = false
			return nil
		}
		edge := explorerGraphEdgeForNode(root)
		if edge == "" {
			session.ExplorerRefreshInPlace = false
			return nil
		}
		explorer.navEdge = edge
		cmd = c.requestExplorerNav(session, root)
	default:
		session.ExplorerRefreshInPlace = false
		return nil
	}
	if cmd == nil {
		session.ExplorerRefreshInPlace = false
		return nil
	}
	session.ExplorerRefreshRequestID = session.ExplorerPendingRequestID
	session.ExplorerRefreshQueued = false
	return cmd
}

// requestExplorerSearch runs a phrase-first search using the current explorer settings.
func (c *chatScreen) requestExplorerSearch(sessionID string, req SearchRequest) tea.Cmd {
	if c == nil || c.service == nil || c.store == nil {
		return nil
	}
	session := c.store.sessionByID(sessionID)
	if session == nil {
		return nil
	}
	requestID := session.ExplorerPendingRequestID
	return func() tea.Msg {
		response, err := c.service.SearchGraph(context.Background(), req)
		return explorerResponseMsg{SessionID: sessionID, RequestID: requestID, Kind: explorerResponseSearch, Search: response, Err: err}
	}
}

// requestExplorerOverview loads one artifact overview payload into the inspector.
func (c *chatScreen) requestExplorerOverview(session *chatSession, item ArtifactListItem) tea.Cmd {
	if c == nil || c.service == nil || session == nil {
		return nil
	}
	req := ArtifactOverviewRequest{
		Scope: GraphScope{
			GraphRefs:   []string{strings.TrimSpace(item.GraphRef)},
			ArtifactRef: strings.TrimSpace(item.ArtifactRef),
			Branch:      strings.TrimSpace(item.Branch),
		},
		Limit:          max(session.Explorer.limit, 10),
		IncludeSummary: true,
		Snapshot:       explorerOverviewSnapshot(session, item),
	}
	c.beginExplorerRequest(session, "Loading artifact overview...")
	requestID := session.ExplorerPendingRequestID
	return func() tea.Msg {
		response, err := c.service.ArtifactOverview(context.Background(), req)
		return explorerResponseMsg{SessionID: session.ID, RequestID: requestID, Kind: explorerResponseOverview, Overview: response, Err: err}
	}
}

// explorerOverviewSnapshot resolves the historical snapshot pin that should be preserved for overview reloads.
func explorerOverviewSnapshot(session *chatSession, item ArtifactListItem) int64 {
	if session == nil || session.Explorer == nil {
		return 0
	}
	explorer := session.Explorer
	if explorer.structureContext != nil {
		if snapshot := explorer.structureContext.snapshotStart; snapshot > 0 {
			return snapshot
		}
	}
	if selected, ok := explorer.selectedNode(); ok {
		if snapshot := selected.snapshotStart; snapshot > 0 {
			return snapshot
		}
	}
	if root, ok := explorer.graphRootNode(); ok {
		if snapshot := root.snapshotStart; snapshot > 0 {
			return snapshot
		}
	}
	if explorer.lineageSnapshot > 0 {
		return explorer.lineageSnapshot
	}
	if item.CurrentSnapshot > 0 {
		return item.CurrentSnapshot
	}
	return 0
}

// requestExplorerNodeFull expands one selected node into the inspector and focuses the detail pane on completion.
func (c *chatScreen) requestExplorerNodeFull(session *chatSession, item graphExplorerNodeItem) tea.Cmd {
	return c.requestExplorerNodeFullWithFocus(session, item, true)
}

// requestExplorerNodeFullAuto expands one selected node into the inspector without stealing focus from list or input browsing.
func (c *chatScreen) requestExplorerNodeFullAuto(session *chatSession, item graphExplorerNodeItem) tea.Cmd {
	return c.requestExplorerNodeFullWithFocus(session, item, false)
}

// requestExplorerNodeFullWithFocus expands one selected node and optionally focuses the inspector when the response lands.
func (c *chatScreen) requestExplorerNodeFullWithFocus(session *chatSession, item graphExplorerNodeItem, focusDetail bool) tea.Cmd {
	if c == nil || c.service == nil || session == nil || session.Explorer == nil {
		return nil
	}
	if session.Explorer.metadataRowSelected(item) {
		return nil
	}
	req := NodeFullRequest{
		Scope: GraphScope{
			GraphRefs:   explorerNodeGraphRefs(session.Explorer, item),
			ArtifactRef: strings.TrimSpace(item.artifactRef),
			Branch:      strings.TrimSpace(item.branch),
		},
		NodeID:         strings.TrimSpace(item.id),
		DetailMode:     graphExplorerNodeFullDetailModeNormal,
		TraversalScope: strings.TrimSpace(session.Explorer.refsScope),
		Limit:          max(session.Explorer.limit, 25),
		Snapshot:       item.snapshotStart,
	}
	if session.Explorer.showRaw {
		req.DetailMode = graphExplorerNodeFullDetailModeRaw
	}
	c.beginExplorerRequest(session, "Loading node detail...")
	requestID := session.ExplorerPendingRequestID
	return func() tea.Msg {
		response, err := c.service.NodeFull(context.Background(), req)
		return explorerResponseMsg{
			SessionID:           session.ID,
			RequestID:           requestID,
			Kind:                explorerResponseNodeFull,
			NodeFull:            response,
			NodeFullFocusDetail: focusDetail,
			Err:                 err,
		}
	}
}

// requestExplorerRefs traverses references from the selected node.
func (c *chatScreen) requestExplorerRefs(session *chatSession, item graphExplorerNodeItem) tea.Cmd {
	if c == nil || c.service == nil || session == nil || session.Explorer == nil {
		return nil
	}
	req := RefsFindRequest{
		Scope: GraphScope{
			GraphRefs:   explorerNodeGraphRefs(session.Explorer, item),
			ArtifactRef: strings.TrimSpace(item.artifactRef),
			Branch:      strings.TrimSpace(item.branch),
		},
		NodeID:         strings.TrimSpace(item.id),
		NodeType:       strings.TrimSpace(session.Explorer.nodeType),
		Direction:      strings.TrimSpace(session.Explorer.refsDirection),
		TraversalScope: strings.TrimSpace(session.Explorer.refsScope),
		Limit:          max(session.Explorer.limit, 20),
		Snapshot:       item.snapshotStart,
	}
	c.beginExplorerRequest(session, "Loading references...")
	requestID := session.ExplorerPendingRequestID
	return func() tea.Msg {
		response, err := c.service.RefsFind(context.Background(), req)
		return explorerResponseMsg{
			SessionID:   session.ID,
			RequestID:   requestID,
			Kind:        explorerResponseRefs,
			Refs:        response,
			RefsContext: item,
			Err:         err,
		}
	}
}

// requestExplorerNav traverses graph edges from the selected node.
func (c *chatScreen) requestExplorerNav(session *chatSession, item graphExplorerNodeItem) tea.Cmd {
	if c == nil || c.service == nil || session == nil || session.Explorer == nil {
		return nil
	}
	req := GraphNavRequest{
		Scope: GraphScope{
			GraphRefs:   explorerNodeGraphRefs(session.Explorer, item),
			ArtifactRef: strings.TrimSpace(item.artifactRef),
			Branch:      strings.TrimSpace(item.branch),
		},
		NodeID:         strings.TrimSpace(item.id),
		Edge:           strings.TrimSpace(session.Explorer.navEdge),
		Direction:      strings.TrimSpace(session.Explorer.navDirection),
		TraversalScope: strings.TrimSpace(session.Explorer.navScope),
		Depth:          session.Explorer.navDepth,
		Limit:          max(session.Explorer.limit/2, 1),
		Snapshot:       item.snapshotStart,
	}
	c.beginExplorerRequest(session, "Traversing graph...")
	requestID := session.ExplorerPendingRequestID
	return func() tea.Msg {
		response, err := c.service.GraphNav(context.Background(), req)
		return explorerResponseMsg{
			SessionID:  session.ID,
			RequestID:  requestID,
			Kind:       explorerResponseNav,
			Nav:        response,
			NavContext: item,
			Err:        err,
		}
	}
}

// requestExplorerStructureNav traverses structural containment edges from the selected node.
func (c *chatScreen) requestExplorerStructureNav(session *chatSession, item graphExplorerNodeItem, direction string, preserveHistory bool) tea.Cmd {
	if c == nil || c.service == nil || session == nil || session.Explorer == nil {
		return nil
	}
	req := GraphNavRequest{
		Scope: GraphScope{
			GraphRefs:   explorerNodeGraphRefs(session.Explorer, item),
			ArtifactRef: strings.TrimSpace(item.artifactRef),
			Branch:      strings.TrimSpace(item.branch),
		},
		NodeID:         strings.TrimSpace(item.id),
		Edge:           "code.contains",
		Direction:      strings.TrimSpace(defaultExplorerValue(direction, "outbound")),
		TraversalScope: "artifact",
		Depth:          1,
		Limit:          max(session.Explorer.limit, 20),
		Snapshot:       item.snapshotStart,
	}
	label := "Browsing structure down..."
	if req.Direction == "inbound" {
		label = "Browsing structure up..."
	}
	c.beginExplorerRequest(session, label)
	requestID := session.ExplorerPendingRequestID
	return func() tea.Msg {
		response, err := c.service.GraphNav(context.Background(), req)
		return explorerResponseMsg{
			SessionID:                session.ID,
			RequestID:                requestID,
			Kind:                     explorerResponseStructure,
			Structure:                response,
			StructureDirection:       req.Direction,
			StructureContext:         item,
			StructurePreserveHistory: preserveHistory,
			Err:                      err,
		}
	}
}

// explorerArtifactFromNode projects one node selection into an artifact-scoped row.
func explorerArtifactFromNode(item graphExplorerNodeItem) ArtifactListItem {
	return ArtifactListItem{
		GraphRef:    strings.TrimSpace(item.graphRef),
		ArtifactRef: strings.TrimSpace(item.artifactRef),
		Branch:      strings.TrimSpace(item.branch),
	}
}

// explorerNodeGraphRefs resolves a single-graph scope for node drill-down requests.
func explorerNodeGraphRefs(explorer *graphExplorerState, item graphExplorerNodeItem) []string {
	if graphRef := strings.TrimSpace(item.graphRef); graphRef != "" {
		return []string{graphRef}
	}
	if explorer == nil {
		return nil
	}
	if explorer.pinActive && strings.TrimSpace(explorer.artifactPin.GraphRef) != "" {
		return []string{strings.TrimSpace(explorer.artifactPin.GraphRef)}
	}
	refs := explorer.graphScopeRefs()
	if len(refs) > 1 {
		return refs[:1]
	}
	return refs
}

func (c *chatScreen) submitMessage() tea.Cmd {
	session := c.store.activeSession()
	if session == nil {
		return nil
	}
	if session.Pending {
		c.logDebug("tui chat submit ignored while pending", "session_id", session.ID)
		return nil
	}
	content := strings.TrimSpace(c.textarea.Value())
	if content == "" {
		return nil
	}
	if session.Kind == chatKindGraphExplorer && session.Explorer != nil {
		explorer := session.Explorer
		req, err := explorer.searchRequest(content)
		if err != nil {
			c.logWarn("tui explorer search rejected", "session_id", session.ID, "err", err)
			return openModalCmd(newErrorModal("Explorer search unavailable", []string{err.Error()}, "explorer-search"))
		}
		c.logInfo(
			"tui explorer search submitted",
			"session_id", session.ID,
			"query_len", len(content),
			"graph_refs", req.GraphRefs,
			"artifact_ref", strings.TrimSpace(req.ArtifactRef),
			"branch", strings.TrimSpace(req.Branch),
			"search_types", req.SearchTypes,
			"fields", req.Fields,
			"vector_field", strings.TrimSpace(req.Field),
			"limit", req.Limit,
		)
		explorer.lastQuery = content
		c.textarea.Reset()
		c.syncComposerForSession(session)
		c.beginExplorerRequest(session, "Searching graph...")
		return tea.Batch(c.spinner.Tick, c.requestExplorerSearch(session.ID, req))
	}
	c.textarea.Reset()
	session.Messages = append(session.Messages, chatMessage{Role: "user", Content: content})
	session.Pending = true
	session.PendingStatus = "Planning tool actions..."
	session.PendingSteps = nil
	session.PendingTrace = nil
	session.PendingStreamed = false
	session.PendingProgressLive = false
	c.ensureViewportForSession(session)
	c.logDebug(
		"tui chat message submitted",
		"session_id", session.ID,
		"kind", session.Kind,
		"mcp_servers", session.MCPServers,
		"graph_refs", session.GraphRefs,
		"content_len", len(content),
	)
	c.renderSession(session)
	return tea.Batch(c.spinner.Tick, c.requestCompletion(session, content))
}

func (c *chatScreen) requestCompletion(session *chatSession, userMessage string) tea.Cmd {
	if session == nil || c.service == nil {
		return nil
	}
	if err := c.ensureChatAuth(session); err != nil {
		return func() tea.Msg {
			return chatResponseMsg{SessionID: session.ID, Err: err}
		}
	}
	maxTokens := c.configuredMaxTokens()
	events := make(chan chatWorkerEvent, 1024)
	return tea.Batch(
		c.runCompletionWorker(session, userMessage, maxTokens, events),
		c.waitForChatWorkerEvent(session.ID, events),
	)
}

// handleChatWorkerEvent consumes one async worker update and schedules the next receive.
func (c *chatScreen) handleChatWorkerEvent(msg chatWorkerEventMsg) tea.Cmd {
	next := c.waitForChatWorkerEvent(msg.SessionID, msg.Stream)
	if c == nil || c.store == nil {
		return next
	}
	session := c.store.sessionByID(msg.SessionID)
	if session == nil {
		c.logWarn("tui chat worker event dropped; session missing", "session_id", msg.SessionID, "kind", msg.Event.Kind)
		return next
	}
	switch msg.Event.Kind {
	case chatWorkerEventProgress:
		label := c.normalizePendingLabel(msg.Event.Progress)
		if label == "" {
			label = "Running MCP tools..."
		}
		session.PendingStatus = label
		session.PendingSteps = appendPendingStep(session.PendingSteps, label, chatPendingStepLimit)
		session.PendingTrace = appendPendingStep(session.PendingTrace, label, chatPendingTraceLimit)
		if appendLiveProgressMessage(session, label) {
			session.PendingProgressLive = true
		}
		c.ensureViewportForSession(session)
		c.renderSession(session)
		return next
	case chatWorkerEventDelta:
		delta := msg.Event.Delta
		if delta == "" {
			return next
		}
		if kind, detail, ok := parseChatStreamMeta(delta); ok {
			label := c.normalizePendingLabel(renderChatStreamMetaLabel(kind, detail))
			if label != "" {
				session.PendingStatus = label
				session.PendingSteps = appendPendingStep(session.PendingSteps, label, chatPendingStepLimit)
				session.PendingTrace = appendPendingStep(session.PendingTrace, label, chatPendingTraceLimit)
				if appendLiveProgressMessage(session, label) {
					session.PendingProgressLive = true
				}
				c.ensureViewportForSession(session)
				c.renderSession(session)
			}
			return next
		}
		if len(session.Messages) == 0 || session.Messages[len(session.Messages)-1].Role != "assistant" {
			session.Messages = append(session.Messages, chatMessage{Role: "assistant", Content: ""})
		}
		last := len(session.Messages) - 1
		session.Messages[last].Content += delta
		session.PendingStreamed = true
		c.ensureViewportForSession(session)
		c.renderSession(session)
		return next
	case chatWorkerEventDone:
		responseCmd := c.handleChatResponse(chatResponseMsg{
			SessionID: msg.SessionID,
			Response:  msg.Event.Response,
			Err:       msg.Event.Err,
		})
		if responseCmd == nil {
			return next
		}
		return tea.Batch(responseCmd, next)
	default:
		return next
	}
}

// handleChatWorkerClosed clears any stuck pending state when a worker closes unexpectedly.
func (c *chatScreen) handleChatWorkerClosed(msg chatWorkerClosedMsg) tea.Cmd {
	if c == nil || c.store == nil {
		return nil
	}
	session := c.store.sessionByID(msg.SessionID)
	if session == nil {
		return nil
	}
	if !session.Pending {
		return nil
	}
	session.Pending = false
	session.PendingStatus = ""
	session.PendingSteps = nil
	session.PendingTrace = nil
	session.PendingStreamed = false
	session.PendingProgressLive = false
	c.ensureViewportForSession(session)
	c.logWarn("tui chat worker closed before completion", "session_id", msg.SessionID)
	c.renderSession(session)
	return openModalCmd(newErrorModal(
		"Chat failed",
		[]string{
			"Chat worker closed before a final response was returned.",
			"Retry the request.",
		},
		"chat-worker-closed",
	))
}

// runCompletionWorker executes one chat request and publishes progress/final events.
func (c *chatScreen) runCompletionWorker(session *chatSession, userMessage string, maxTokens int, events chan<- chatWorkerEvent) tea.Cmd {
	if c == nil || c.service == nil || session == nil {
		return nil
	}
	return func() tea.Msg {
		defer close(events)
		ctx := context.Background()
		if session.Kind == chatKindGraph {
			showPlannerProgress := true
			if c.service != nil {
				showPlannerProgress = c.service.Config().TUI.PlannerProgressVisible()
			}
			var progressFn func(MCPChatProgress)
			if showPlannerProgress {
				progressFn = func(progress MCPChatProgress) {
					c.emitChatWorkerProgress(events, progress)
				}
			}
			prompt := buildChatPrompt(session, userMessage, nil)
			prompt = trimChatPromptToTokenBudget(prompt, session.Model, c.configuredPromptTokenLimit())
			response, err := c.service.MCPChatCompletion(ctx, MCPChatRequest{
				SessionID:   session.ID,
				InstanceIDs: append([]string{}, session.MCPServers...),
				Query:       userMessage,
				Prompt:      prompt,
				ProviderRef: session.Provider,
				Model:       session.Model,
				MaxTokens:   maxTokens,
				Temperature: 0.2,
				Stream: func(delta string) {
					c.emitChatWorkerDelta(events, delta)
				},
				Progress: progressFn,
			})
			c.emitChatWorkerDone(events, response, err)
			return nil
		}
		prompt := buildChatPrompt(session, userMessage, nil)
		prompt = trimChatPromptToTokenBudget(prompt, session.Model, c.configuredPromptTokenLimit())
		response, err := c.service.ChatCompletion(ctx, ChatRequest{
			ProviderRef: session.Provider,
			Model:       session.Model,
			Prompt:      prompt,
			MaxTokens:   maxTokens,
			Temperature: 0.2,
			Stream: func(delta string) {
				c.emitChatWorkerDelta(events, delta)
			},
		})
		c.emitChatWorkerDone(events, response, err)
		return nil
	}
}

// waitForChatWorkerEvent blocks until the next async chat worker event is available.
func (c *chatScreen) waitForChatWorkerEvent(sessionID string, stream <-chan chatWorkerEvent) tea.Cmd {
	if strings.TrimSpace(sessionID) == "" || stream == nil {
		return nil
	}
	return func() tea.Msg {
		event, ok := <-stream
		if !ok {
			return chatWorkerClosedMsg{SessionID: sessionID}
		}
		return chatWorkerEventMsg{
			SessionID: sessionID,
			Stream:    stream,
			Event:     event,
		}
	}
}

// emitChatWorkerProgress enqueues one progress update.
func (c *chatScreen) emitChatWorkerProgress(events chan<- chatWorkerEvent, progress MCPChatProgress) {
	if c == nil || events == nil {
		return
	}
	label := strings.TrimSpace(progress.Detail)
	if label == "" {
		label = "Running MCP tools..."
	}
	c.emitChatWorkerEvent(events, chatWorkerEvent{Kind: chatWorkerEventProgress, Progress: label})
}

// emitChatWorkerDelta enqueues one streamed response chunk and preserves ordering.
func (c *chatScreen) emitChatWorkerDelta(events chan<- chatWorkerEvent, delta string) {
	if c == nil || events == nil {
		return
	}
	if delta == "" {
		return
	}
	c.emitChatWorkerEvent(events, chatWorkerEvent{Kind: chatWorkerEventDelta, Delta: delta})
}

// emitChatWorkerDone enqueues the terminal worker event.
func (c *chatScreen) emitChatWorkerDone(events chan<- chatWorkerEvent, response string, err error) {
	if c == nil || events == nil {
		return
	}
	c.emitChatWorkerEvent(events, chatWorkerEvent{
		Kind:     chatWorkerEventDone,
		Response: response,
		Err:      err,
	})
}

// emitChatWorkerEvent sends one worker event while guarding against closed-channel panics.
func (c *chatScreen) emitChatWorkerEvent(events chan<- chatWorkerEvent, event chatWorkerEvent) {
	if c == nil || events == nil {
		return
	}
	defer func() {
		_ = recover()
	}()
	events <- event
}

// configuredMaxTokens returns the chat output token cap from config.
func (c *chatScreen) configuredMaxTokens() int {
	if c == nil || c.service == nil {
		return chatDefaultMaxTokens
	}
	configured := c.service.Config().Chat.MaxTokens
	if configured <= 0 {
		return chatDefaultMaxTokens
	}
	return configured
}

// configuredPromptTokenLimit returns the configured chat prompt input token budget.
func (c *chatScreen) configuredPromptTokenLimit() int {
	if c == nil || c.service == nil {
		return core.DefaultChatPromptTokenLimit
	}
	configured := c.service.Config().Chat.PromptTokenLimit
	if configured <= 0 {
		return core.DefaultChatPromptTokenLimit
	}
	return configured
}

func (c *chatScreen) handleChatResponse(msg chatResponseMsg) tea.Cmd {
	session := c.store.sessionByID(msg.SessionID)
	if session == nil {
		c.logWarn("tui chat response dropped; session missing", "session_id", msg.SessionID)
		return nil
	}
	pendingStatus := strings.TrimSpace(session.PendingStatus)
	pendingTrace := append([]string{}, session.PendingTrace...)
	session.Pending = false
	session.PendingStatus = ""
	session.PendingSteps = nil
	session.PendingTrace = nil
	streamed := session.PendingStreamed
	session.PendingStreamed = false
	progressLive := session.PendingProgressLive
	session.PendingProgressLive = false
	c.ensureViewportForSession(session)
	c.logDebug("tui chat response received", "session_id", msg.SessionID, "response_len", len(strings.TrimSpace(msg.Response)), "has_error", msg.Err != nil)
	if msg.Err != nil {
		body := chatFailureDetails(msg.Err)
		return openModalCmd(newErrorModal(
			"Chat failed",
			body,
			"chat-error",
		))
	}
	response := strings.TrimSpace(msg.Response)
	if response == "" && !streamed {
		c.logWarn("tui chat response was empty", "session_id", msg.SessionID)
		return openModalCmd(newErrorModal(
			"Chat failed",
			[]string{
				"Provider returned an empty response.",
				"Try again, switch model/provider, or check provider status and limits.",
			},
			"chat-empty",
		))
	}
	if streamed {
		if len(session.Messages) == 0 || session.Messages[len(session.Messages)-1].Role != "assistant" {
			session.Messages = append(session.Messages, chatMessage{Role: "assistant", Content: ""})
		}
		if response != "" {
			last := len(session.Messages) - 1
			session.Messages[last].Content = response
		}
		if !progressLive {
			appendCompletedProgressTrace(session, pendingStatus, pendingTrace)
		}
		c.renderSession(session)
		return nil
	}
	if !progressLive {
		appendCompletedProgressTrace(session, pendingStatus, pendingTrace)
	}
	session.Messages = append(session.Messages, chatMessage{Role: "assistant", Content: ""})
	c.stream = &chatStreamState{
		SessionID: msg.SessionID,
		Runes:     []rune(response),
		Offset:    0,
	}
	c.renderSession(session)
	return c.nextStreamTick()
}

// chatFailureDetails returns actionable error text for common chat failure classes.
func chatFailureDetails(err error) []string {
	if err == nil {
		return []string{"Unknown chat error.", "Retry the request."}
	}
	message := strings.TrimSpace(err.Error())
	lower := strings.ToLower(message)
	if chatFailureLooksLikeContextWindow(lower) {
		return []string{
			message,
			"The request exceeded the model context/token window for this turn.",
			"Start a new chat, shorten the request, or reduce retained history/context before retrying.",
		}
	}
	if strings.Contains(lower, "failed to parse object") || strings.Contains(lower, "no tool call generated") {
		return []string{
			message,
			"The model failed structured output generation for this turn.",
			"Retry, switch model, or set providers.<name>.object_mode = \"json\" in .hylla/config.toml.",
		}
	}
	if strings.Contains(lower, "graph chat tool loop failed") {
		return []string{
			message,
			"Graph chat planner failed before tool execution completed.",
			"Retry, switch model, or set providers.<name>.object_mode = \"json\" in .hylla/config.toml.",
		}
	}
	return []string{
		message,
		"Check provider and API key settings, then retry.",
	}
}

// chatFailureLooksLikeContextWindow reports whether a chat error indicates model context/token limits were exceeded.
func chatFailureLooksLikeContextWindow(lower string) bool {
	if strings.TrimSpace(lower) == "" {
		return false
	}
	hints := []string{
		"context length exceeded",
		"context_length_exceeded",
		"maximum context length",
		"max context length",
		"context window",
		"too many tokens",
		"token limit exceeded",
		"prompt is too long",
		"request is too large",
		"input is too long",
	}
	for _, hint := range hints {
		if strings.Contains(lower, hint) {
			return true
		}
	}
	return false
}

// handleChatStreamTick appends the next response chunk into the assistant message.
func (c *chatScreen) handleChatStreamTick() tea.Cmd {
	if c.stream == nil || c.store == nil {
		return nil
	}
	session := c.store.sessionByID(c.stream.SessionID)
	if session == nil {
		c.logWarn("tui chat stream cancelled; session missing", "session_id", c.stream.SessionID)
		c.stream = nil
		return nil
	}
	if len(session.Messages) == 0 || session.Messages[len(session.Messages)-1].Role != "assistant" {
		session.Messages = append(session.Messages, chatMessage{Role: "assistant", Content: ""})
	}
	const chunkSize = 24
	start := c.stream.Offset
	end := start + chunkSize
	if end > len(c.stream.Runes) {
		end = len(c.stream.Runes)
	}
	chunk := string(c.stream.Runes[start:end])
	last := len(session.Messages) - 1
	session.Messages[last].Content += chunk
	c.stream.Offset = end
	c.renderSession(session)
	if c.stream.Offset >= len(c.stream.Runes) {
		c.logDebug("tui chat stream completed", "session_id", session.ID, "response_len", len(session.Messages[last].Content))
		c.stream = nil
		return nil
	}
	return c.nextStreamTick()
}

// nextStreamTick schedules the next streamed response chunk render.
func (c *chatScreen) nextStreamTick() tea.Cmd {
	return tea.Tick(20*time.Millisecond, func(time.Time) tea.Msg {
		return chatStreamTickMsg{}
	})
}

func (c *chatScreen) renderSession(session *chatSession) {
	if session == nil {
		return
	}
	atBottom := session.Viewport.AtBottom() || strings.TrimSpace(session.Viewport.View()) == ""
	oldOffset := session.Viewport.YOffset
	var chunks []string
	frameWidth, _ := chatPaneFrameSize()
	wrapWidth := session.Viewport.Width
	if wrapWidth <= 0 {
		wrapWidth = c.chatInnerWidth()
	}
	wrapWidth -= frameWidth / 2
	if wrapWidth < 16 {
		wrapWidth = 16
	}
	for _, message := range session.Messages {
		label := "Assistant"
		switch message.Role {
		case "user":
			label = "You"
		case "progress":
			label = "Planner"
		}
		content := fmt.Sprintf("**%s:**\n\n%s", label, message.Content)
		rendered := c.renderer.render(content, wrapWidth)
		if strings.TrimSpace(rendered) == "" {
			rendered = content
		}
		chunks = append(chunks, strings.TrimSuffix(rendered, "\n"))
	}
	setViewportContent(&session.Viewport, strings.Join(chunks, "\n\n"), false, atBottom, oldOffset)
	c.logDebug("tui chat viewport rendered", "session_id", session.ID, "messages", len(session.Messages), "viewport_chars", len(session.Viewport.View()))
}

// setViewportContent replaces viewport content while preserving either top, bottom, or the current scroll offset.
func setViewportContent(view *viewport.Model, content string, resetTop bool, stickBottom bool, oldOffset int) {
	if view == nil {
		return
	}
	view.SetContent(content)
	switch {
	case resetTop:
		view.GotoTop()
	case stickBottom:
		view.GotoBottom()
	default:
		view.SetYOffset(oldOffset)
	}
}

// logSidebarLayout emits one deduplicated sidebar layout snapshot for TUI diagnostics.
func (c *chatScreen) logSidebarLayout(innerWidth int, chatOuter int, procOuter int) {
	if c == nil {
		return
	}
	signature := fmt.Sprintf(
		"sidebar=%d inner=%d chat_outer=%d proc_outer=%d focus=%s chat_items=%d proc_items=%d",
		c.sidebarW,
		innerWidth,
		chatOuter,
		procOuter,
		c.focus.String(),
		len(c.chatList.Items()),
		len(c.procList.Items()),
	)
	if signature == c.lastSidebarLayoutLog {
		return
	}
	c.lastSidebarLayoutLog = signature
	c.logDebug(
		"tui sidebar layout",
		"sidebar_width", c.sidebarW,
		"sidebar_inner_width", innerWidth,
		"chat_outer_height", chatOuter,
		"process_outer_height", procOuter,
		"chat_items", len(c.chatList.Items()),
		"process_items", len(c.procList.Items()),
		"focus", c.focus.String(),
	)
}

// logExplorerLayout emits one deduplicated explorer layout snapshot for corruption diagnostics.
func (c *chatScreen) logExplorerLayout(reason string, session *chatSession, rendered string) {
	if c == nil || session == nil || session.Explorer == nil {
		return
	}
	explorer := session.Explorer
	selectionKind := "none"
	selectionID := ""
	selectionTitle := ""
	graphRootID := ""
	if root, ok := explorer.graphRootNode(); ok {
		graphRootID = strings.TrimSpace(root.id)
	}
	if item, ok := explorer.selectedNode(); ok {
		selectionKind = "node"
		selectionID = strings.TrimSpace(item.id)
		selectionTitle = strings.TrimSpace(item.Title())
	} else if item, ok := explorer.selectedArtifact(); ok {
		selectionKind = "artifact"
		selectionID = strings.TrimSpace(item.ArtifactRef)
		selectionTitle = strings.TrimSpace(explorerArtifactRefLabel(item.ArtifactRef, item.Branch))
	}
	renderedWidth := 0
	renderedHeight := 0
	if strings.TrimSpace(rendered) != "" {
		renderedWidth = lipgloss.Width(rendered)
		renderedHeight = lipgloss.Height(rendered)
	}
	detailChars := len(strings.TrimSpace(explorer.detailText)) + len(strings.TrimSpace(explorer.detailRaw))
	signature := fmt.Sprintf(
		"%s|focus=%s|view=%s|mode=%s|ew=%d|eh=%d|lw=%d|lh=%d|dw=%d|dh=%d|items=%d|idx=%d|sel=%s|detail=%d|offset=%d|rw=%d|rh=%d",
		reason,
		c.focus.String(),
		c.view.String(),
		explorer.listMode,
		explorer.width,
		explorer.height,
		explorer.list.Width(),
		explorer.list.Height(),
		explorer.detail.Width,
		explorer.detail.Height,
		len(explorer.list.Items()),
		explorer.list.Index(),
		selectionID,
		detailChars,
		explorer.detail.YOffset,
		renderedWidth,
		renderedHeight,
	)
	if signature == c.lastExplorerLayoutLog {
		return
	}
	c.lastExplorerLayoutLog = signature
	c.logDebug(
		"tui explorer layout",
		"reason", strings.TrimSpace(reason),
		"session_id", strings.TrimSpace(session.ID),
		"focus", c.focus.String(),
		"view", c.view.String(),
		"chat_inner_width", c.chatInnerWidth(),
		"chat_body_height", c.chatBodyInnerHeight(),
		"explorer_width", explorer.width,
		"explorer_height", explorer.height,
		"list_mode", string(explorer.listMode),
		"list_width", explorer.list.Width(),
		"list_height", explorer.list.Height(),
		"detail_width", explorer.detail.Width,
		"detail_height", explorer.detail.Height,
		"item_count", len(explorer.list.Items()),
		"selected_index", explorer.list.Index(),
		"selection_kind", selectionKind,
		"selection_id", selectionID,
		"selection_title", selectionTitle,
		"detail_title", strings.TrimSpace(explorer.detailTitle),
		"detail_chars", detailChars,
		"detail_offset", explorer.detail.YOffset,
		"detail_at_top", explorer.detail.AtTop(),
		"detail_at_bottom", explorer.detail.AtBottom(),
		"pending", session.Pending,
		"graph_mode", explorer.inGraphMode(),
		"graph_root_id", graphRootID,
		"graph_edge", strings.TrimSpace(explorer.navEdge),
		"graph_direction", strings.TrimSpace(explorer.navDirection),
		"graph_frontier_count_raw", len(explorerNavigationResults(explorer.navigation)),
		"graph_frontier_count_filtered", len(explorer.navigationFrontier()),
		"structure_history_depth", len(explorer.structureHistory),
		"rendered_width", renderedWidth,
		"rendered_height", renderedHeight,
	)
	if explorer.detail.Width <= 0 || explorer.detail.Height <= 0 || explorer.list.Width() <= 0 || explorer.list.Height() <= 0 {
		c.logWarn(
			"tui explorer layout suspicious",
			"reason", strings.TrimSpace(reason),
			"session_id", strings.TrimSpace(session.ID),
			"list_width", explorer.list.Width(),
			"list_height", explorer.list.Height(),
			"detail_width", explorer.detail.Width,
			"detail_height", explorer.detail.Height,
		)
	}
	if strings.TrimSpace(selectionID) != "" && detailChars == 0 {
		c.logWarn(
			"tui explorer detail unexpectedly blank",
			"reason", strings.TrimSpace(reason),
			"session_id", strings.TrimSpace(session.ID),
			"selection_kind", selectionKind,
			"selection_id", selectionID,
			"list_mode", string(explorer.listMode),
			"detail_title", strings.TrimSpace(explorer.detailTitle),
		)
	}
	if renderedWidth > c.chatInnerWidth() {
		c.logWarn(
			"tui explorer render wider than chat pane",
			"reason", strings.TrimSpace(reason),
			"session_id", strings.TrimSpace(session.ID),
			"rendered_width", renderedWidth,
			"chat_inner_width", c.chatInnerWidth(),
		)
	}
}

// chatPaneFrameSize returns horizontal and vertical frame costs for chat panes.
func chatPaneFrameSize() (int, int) {
	style := paneFrameStyle(false)
	return style.GetHorizontalFrameSize(), style.GetVerticalFrameSize()
}

// explorerNavigationResults returns the raw graph-nav rows when available.
func explorerNavigationResults(response *GraphNavResponse) []GraphNavItem {
	if response == nil {
		return nil
	}
	return response.Results
}

func (c *chatScreen) closeActive() {
	if c.store == nil {
		return
	}
	c.store.removeActive()
	c.syncLists()
	c.syncComposerForActiveSession()
	c.ensureViewport()
}

// hasPendingSession reports whether any chat request is currently in flight.
func (c *chatScreen) hasPendingSession() bool {
	if c == nil || c.store == nil {
		return false
	}
	for _, session := range c.store.sessions {
		if session != nil && session.Pending {
			return true
		}
	}
	return false
}

// debugLogWriter captures optional debug logging capabilities from the service adapter.
type debugLogWriter interface {
	Debug(message string, kv ...any)
}

// infoLogWriter captures optional info logging capabilities from the service adapter.
type infoLogWriter interface {
	Info(message string, kv ...any)
}

// warnLogWriter captures optional warning logging capabilities from the service adapter.
type warnLogWriter interface {
	Warn(message string, kv ...any)
}

// errorLogWriter captures optional error logging capabilities from the service adapter.
type errorLogWriter interface {
	Error(message string, kv ...any)
}

// logDebug writes a debug event when the TUI service supports it.
func (c *chatScreen) logDebug(message string, kv ...any) {
	if c == nil || c.service == nil {
		return
	}
	log, ok := c.service.(debugLogWriter)
	if !ok {
		return
	}
	log.Debug(message, kv...)
}

// logInfo writes an info event when the TUI service supports it.
func (c *chatScreen) logInfo(message string, kv ...any) {
	if c == nil || c.service == nil {
		return
	}
	log, ok := c.service.(infoLogWriter)
	if !ok {
		return
	}
	log.Info(message, kv...)
}

// logWarn writes a warning event when the TUI service supports it.
func (c *chatScreen) logWarn(message string, kv ...any) {
	if c == nil || c.service == nil {
		return
	}
	log, ok := c.service.(warnLogWriter)
	if !ok {
		return
	}
	log.Warn(message, kv...)
}

// logError writes an error event when the TUI service supports it.
func (c *chatScreen) logError(message string, kv ...any) {
	if c == nil || c.service == nil {
		return
	}
	log, ok := c.service.(errorLogWriter)
	if !ok {
		return
	}
	log.Error(message, kv...)
}

func (c *chatScreen) ensureChatAuth(session *chatSession) error {
	if c == nil || session == nil || c.service == nil {
		return fmt.Errorf("chat session is unavailable")
	}
	config := c.service.Config()
	providerRef := strings.TrimSpace(session.Provider)
	if providerRef == "" {
		providerRef = strings.TrimSpace(config.Chat.ProviderRef)
	}
	if providerRef == "" {
		providerRef = strings.TrimSpace(config.Enrichment.ProviderRef)
	}
	if providerRef == "" {
		return fmt.Errorf("no chat provider configured")
	}
	if err := ensureProviderAuth(config, providerRef); err != nil {
		return err
	}
	return nil
}

// chatResponseMsg returns chat completion data to the UI.
type chatResponseMsg struct {
	SessionID string
	Response  string
	Err       error
}

// appendPendingStep appends a bounded progress row history and drops adjacent duplicates.
func appendPendingStep(steps []string, label string, max int) []string {
	label = strings.TrimSpace(label)
	if label == "" {
		return steps
	}
	if max <= 0 {
		max = 1
	}
	if len(steps) > 0 && strings.TrimSpace(steps[len(steps)-1]) == label {
		return steps
	}
	next := append(steps, label)
	if len(next) <= max {
		return next
	}
	return append([]string{}, next[len(next)-max:]...)
}

// appendLiveProgressMessage persists one in-flight progress row into visible chat history.
func appendLiveProgressMessage(session *chatSession, label string) bool {
	if session == nil || session.Kind != chatKindGraph {
		return false
	}
	label = strings.TrimSpace(label)
	if label == "" {
		return false
	}
	if len(session.Messages) > 0 {
		last := session.Messages[len(session.Messages)-1]
		if strings.TrimSpace(strings.ToLower(last.Role)) == "progress" && strings.TrimSpace(last.Content) == label {
			return false
		}
	}
	session.Messages = append(session.Messages, chatMessage{
		Role:    "progress",
		Content: label,
	})
	return true
}

// appendCompletedProgressTrace persists one bounded progress trace into chat history.
func appendCompletedProgressTrace(session *chatSession, pendingStatus string, pendingTrace []string) {
	if session == nil || session.Kind != chatKindGraph {
		return
	}
	content := completedProgressTraceText(pendingStatus, pendingTrace)
	if content == "" {
		return
	}
	if len(session.Messages) > 0 {
		last := session.Messages[len(session.Messages)-1]
		if strings.TrimSpace(strings.ToLower(last.Role)) == "progress" && strings.TrimSpace(last.Content) == strings.TrimSpace(content) {
			return
		}
	}
	session.Messages = append(session.Messages, chatMessage{
		Role:    "progress",
		Content: content,
	})
}

// completedProgressTraceText renders one user-visible progress transcript block.
func completedProgressTraceText(pendingStatus string, pendingTrace []string) string {
	lines := make([]string, 0, len(pendingTrace)+2)
	lines = append(lines, "Execution trace")
	for _, step := range pendingTrace {
		step = strings.TrimSpace(step)
		if step == "" {
			continue
		}
		lines = append(lines, "- "+step)
	}
	pendingStatus = strings.TrimSpace(pendingStatus)
	if pendingStatus != "" {
		if len(lines) == 1 || !strings.EqualFold(strings.TrimPrefix(lines[len(lines)-1], "- "), pendingStatus) {
			lines = append(lines, "- "+pendingStatus)
		}
	}
	if len(lines) <= 1 {
		return ""
	}
	return strings.Join(lines, "\n")
}

// parseChatStreamMeta parses non-text stream metadata payloads.
func parseChatStreamMeta(delta string) (string, string, bool) {
	delta = strings.TrimSpace(delta)
	if !strings.HasPrefix(delta, chatStreamMetaPrefix) {
		return "", "", false
	}
	rest := strings.TrimPrefix(delta, chatStreamMetaPrefix)
	end := strings.Index(rest, chatStreamMetaSuffix)
	if end <= 0 {
		return "", "", false
	}
	kind := strings.TrimSpace(rest[:end])
	detail := strings.TrimSpace(rest[end+1:])
	if kind == "" {
		return "", "", false
	}
	return kind, detail, true
}

// renderChatStreamMetaLabel converts stream metadata chunks into progress labels.
func renderChatStreamMetaLabel(kind string, detail string) string {
	kind = strings.ToLower(strings.TrimSpace(kind))
	detail = strings.TrimSpace(detail)
	switch kind {
	case "reasoning":
		if detail == "" {
			return "Reasoning..."
		}
		return "Reasoning: " + detail
	case "tool_input":
		if detail == "" {
			return "Streaming tool input..."
		}
		return "Tool input: " + detail
	case "tool_call":
		if detail == "" {
			return "Calling tool..."
		}
		return "Tool call: " + detail
	case "tool_result":
		if detail == "" {
			return "Tool returned output..."
		}
		return "Tool result: " + detail
	default:
		if detail == "" {
			return "Streaming intermediate output..."
		}
		return detail
	}
}

func buildChatPrompt(session *chatSession, userMessage string, context []SearchResult) string {
	var builder strings.Builder
	switch session.Kind {
	case chatKindGettingStarted:
		builder.WriteString("You are a helpful guide for Hylla. Use the embedded guide below to answer.\n\n")
		builder.WriteString("Hylla guide:\n")
		builder.WriteString(session.Guide)
		builder.WriteString("\n\n")
	case chatKindGraph:
		builder.WriteString("You are a Hylla graph assistant. Use MCP tool outputs when they are provided.\n\n")
		if len(session.MCPServers) > 0 {
			_, _ = fmt.Fprintf(&builder, "Selected MCP servers: %s\n\n", strings.Join(session.MCPServers, ", "))
		}
		if len(session.GraphRefs) > 0 {
			_, _ = fmt.Fprintf(&builder, "Selected graphs: %s\n\n", strings.Join(session.GraphRefs, ", "))
		}
		if len(context) > 0 {
			builder.WriteString("Context:\n")
			for i, item := range context {
				if i >= 6 {
					break
				}
				snippet := strings.TrimSpace(item.Docstring)
				if snippet == "" {
					snippet = strings.TrimSpace(item.Summary)
				}
				if snippet == "" {
					continue
				}
				_, _ = fmt.Fprintf(&builder, "- [%s] %s: %s\n", item.GraphRef, item.FilePath, snippet)
			}
			builder.WriteString("\n")
		}
	}
	builder.WriteString("Conversation:\n")
	for _, message := range session.Messages {
		normalizedRole := strings.ToLower(strings.TrimSpace(message.Role))
		if normalizedRole == "progress" {
			// Keep progress/control traces visible in UI history, but do not feed
			// control transcript rows back into model prompts.
			continue
		}
		role := "User"
		if normalizedRole != "" {
			role = strings.ToUpper(normalizedRole[:1]) + normalizedRole[1:]
		}
		_, _ = fmt.Fprintf(&builder, "%s: %s\n", role, message.Content)
	}
	userMessage = strings.TrimSpace(userMessage)
	if userMessage != "" && !chatHistoryEndsWithUserMessage(session.Messages, userMessage) {
		_, _ = fmt.Fprintf(&builder, "User: %s\n", userMessage)
	}
	builder.WriteString("Assistant:")
	return builder.String()
}

// chatHistoryEndsWithUserMessage reports whether the latest conversation turn already matches userMessage.
func chatHistoryEndsWithUserMessage(messages []chatMessage, userMessage string) bool {
	if len(messages) == 0 {
		return false
	}
	last := messages[len(messages)-1]
	if strings.ToLower(strings.TrimSpace(last.Role)) != "user" {
		return false
	}
	return strings.TrimSpace(last.Content) == strings.TrimSpace(userMessage)
}

// chatSetupScreen collects inputs for a new chat.
type chatSetupScreen struct {
	service Service
	store   *chatStore
	kind    chatKind
	step    int
	form    *huh.Form
	width   int
	height  int
	// selections
	providerRef string
	model       string
	customModel string
	mcpServers  []string
	graphRefs   []string
	mcpCount    int
	guide       string
}

func newChatSetup(service Service, store *chatStore, kind chatKind, guide string) screen {
	screen := &chatSetupScreen{
		service: service,
		store:   store,
		kind:    kind,
		guide:   guide,
	}
	screen.buildProviderForm()
	return screen
}

func (c *chatSetupScreen) ID() screenID {
	return screenChatSetup
}

func (c *chatSetupScreen) Init() tea.Cmd {
	if c.form == nil {
		return nil
	}
	return c.form.Init()
}

func (c *chatSetupScreen) SetSize(width, height int) {
	c.width = width
	c.height = height
	c.applyFormWidth()
}

func (c *chatSetupScreen) Help() string {
	if c.step == 2 {
		return renderHelpLine(c.width, keyUpDownMove, keySpaceToggle, keyEnterNext, keyEscBack, keyCtrlCQuit)
	}
	return renderHelpLine(c.width, keyUpDownMove, keyEnterSelect, keyEscBack, keyCtrlCQuit)
}

func (c *chatSetupScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	if c.form == nil {
		return c, nil
	}
	form, cmd := c.form.Update(msg)
	if updated, ok := form.(*huh.Form); ok {
		c.form = updated
	}
	if c.form.State == huh.StateCompleted {
		switch c.step {
		case 0:
			if strings.TrimSpace(c.providerRef) == "" {
				c.providerRef = c.defaultProviderRef()
			}
			if strings.TrimSpace(c.providerRef) == "" {
				return c, tea.Batch(
					showWorkspaceCmd(false),
					openModalCmd(newErrorModal(
						"No provider configured",
						[]string{"Configure at least one provider in .hylla/config.toml."},
						"chat-provider-missing",
					)),
				)
			}
			c.step = 1
			c.buildModelForm()
			return c, c.form.Init()
		case 1:
			if strings.TrimSpace(c.model) == "" {
				c.model = c.defaultModel()
			}
			if strings.TrimSpace(c.model) == "custom" || strings.TrimSpace(c.model) == "" {
				c.model = strings.TrimSpace(c.customModel)
			}
			if strings.TrimSpace(c.model) == "" {
				return c, tea.Batch(
					c.resetForm(),
					openModalCmd(newErrorModal(
						"No model selected",
						[]string{"Select a model or choose custom model input."},
						"chat-model-missing",
					)),
				)
			}
			if c.kind == chatKindGraph {
				c.step = 2
				c.buildGraphForm()
				if c.mcpCount == 0 {
					return c, tea.Batch(
						showWorkspaceCmd(false),
						openModalCmd(newErrorModal(
							"MCP server required",
							[]string{
								"Graph chat needs a running MCP server.",
								"Open Home (ctrl+k): Start MCP (defaults) or Manage processes.",
							},
							"chat-mcp-required",
						)),
					)
				}
				return c, c.form.Init()
			}
			return c, c.finalizeChat()
		case 2:
			c.graphRefs = c.selectedGraphRefs()
			if len(c.mcpServers) == 0 {
				resetCmd := c.resetForm()
				return c, tea.Batch(
					resetCmd,
					openModalCmd(newErrorModal(
						"Select an MCP server",
						[]string{"Choose at least one running MCP server for graph chat."},
						"chat-mcp",
					)),
				)
			}
			return c, c.finalizeChat()
		}
	}
	return c, cmd
}

func (c *chatSetupScreen) View() string {
	if c.form == nil {
		return ""
	}
	return screenFrameStyle().Render(strings.TrimRight(c.form.View(), "\n"))
}

// applyFormWidth constrains the chat-setup form to the framed content width.
func (c *chatSetupScreen) applyFormWidth() {
	if c == nil || c.form == nil || c.width <= 0 {
		return
	}
	c.form.WithWidth(screenFrameContentWidth(c.width))
}

func (c *chatSetupScreen) buildProviderForm() {
	options := []huh.Option[string]{}
	config := c.service.Config()
	for name, provider := range config.Providers {
		label := name
		if strings.TrimSpace(provider.Type) != "" {
			label = fmt.Sprintf("%s (%s)", name, provider.Type)
		}
		options = append(options, huh.NewOption(label, name))
	}
	sort.Slice(options, func(i, j int) bool { return options[i].Value < options[j].Value })
	defaultRef := c.defaultProviderRef()
	if defaultRef != "" {
		options = append([]huh.Option[string]{huh.NewOption(fmt.Sprintf("Use config default (%s)", defaultRef), "")}, options...)
	}
	c.providerRef = defaultRef
	if len(options) == 0 {
		options = append(options, huh.NewOption("Back to chat menu", ""))
	}
	c.form = huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Choose a chat provider").
				Options(options...).
				Value(&c.providerRef),
		).
			Title("Chat provider").
			Description("Pick the LLM provider for chat. Configure API keys in .hylla/.env."),
	).WithShowHelp(false).WithShowErrors(false)
	c.applyFormWidth()
}

// buildForm rebuilds the current step form for the chat setup flow.
func (c *chatSetupScreen) buildForm() {
	switch c.step {
	case 1:
		c.buildModelForm()
	case 2:
		c.buildGraphForm()
	default:
		c.buildProviderForm()
	}
}

func (c *chatSetupScreen) buildModelForm() {
	models := modelsForProvider(c.service.Config(), c.providerRef, allowlistForService(c.service))
	defaultModel := c.defaultModel()
	c.model = defaultModel
	if len(models) == 0 {
		c.form = huh.NewForm(
			huh.NewGroup(
				huh.NewInput().
					Title("Enter a model").
					Value(&c.customModel),
			).
				Title("Chat model").
				Description("Enter the model name supported by your provider."),
		).WithShowHelp(false).WithShowErrors(false)
		c.applyFormWidth()
		return
	}
	options := make([]huh.Option[string], 0, len(models)+1)
	if defaultModel != "" {
		options = append(options, huh.NewOption(fmt.Sprintf("Use config default (%s)", defaultModel), ""))
	}
	for _, model := range models {
		options = append(options, huh.NewOption(model, model))
	}
	options = append(options, huh.NewOption("Custom...", "custom"))
	c.form = huh.NewForm(
		huh.NewGroup(
			huh.NewSelect[string]().
				Title("Choose a model").
				Options(options...).
				Value(&c.model),
		).
			Title("Chat model").
			Description("Select a known model, or choose Custom to enter another."),
		huh.NewGroup(
			huh.NewInput().
				Title("Custom model").
				Value(&c.customModel),
		).WithHideFunc(func() bool {
			return c.model != "custom"
		}),
	).WithShowHelp(false).WithShowErrors(false)
	c.applyFormWidth()
}

// defaultProviderRef resolves provider defaults from chat then enrichment config.
func (c *chatSetupScreen) defaultProviderRef() string {
	if c == nil || c.service == nil {
		return ""
	}
	config := c.service.Config()
	defaultRef := strings.TrimSpace(config.Chat.ProviderRef)
	if defaultRef == "" {
		defaultRef = strings.TrimSpace(config.Enrichment.ProviderRef)
	}
	return defaultRef
}

// defaultModel resolves model defaults from chat then enrichment config.
func (c *chatSetupScreen) defaultModel() string {
	if c == nil || c.service == nil {
		return ""
	}
	config := c.service.Config()
	defaultModel := strings.TrimSpace(config.Chat.Model)
	if defaultModel == "" {
		defaultModel = strings.TrimSpace(config.Enrichment.Model)
	}
	return defaultModel
}

func (c *chatSetupScreen) buildGraphForm() {
	options := []huh.Option[string]{}
	instances := []MCPInstance{}
	if c.service != nil {
		instances = c.service.MCPInstances()
	}
	sort.Slice(instances, func(i, j int) bool { return instances[i].ID < instances[j].ID })
	for _, instance := range instances {
		id := strings.TrimSpace(instance.ID)
		if id == "" {
			continue
		}
		label := formatMCPInstanceLabel(instance)
		options = append(options, huh.NewOption(label, id))
	}
	c.mcpCount = len(options)
	if len(options) > 0 && len(c.mcpServers) == 0 {
		c.mcpServers = []string{options[0].Value}
	}
	selected := map[string]struct{}{}
	for _, ref := range c.mcpServers {
		selected[strings.TrimSpace(ref)] = struct{}{}
	}
	for idx := range options {
		if _, ok := selected[options[idx].Value]; ok {
			options[idx] = options[idx].Selected(true)
		}
	}
	c.graphRefs = c.selectedGraphRefs()
	description := "Select one or more running MCP servers. Return to the main menu to start MCP if needed."
	if len(options) == 0 {
		description = "No running MCP servers detected. Start one from the main menu, then try again."
	}
	c.form = huh.NewForm(
		huh.NewGroup(
			huh.NewMultiSelect[string]().
				Title("Select MCP servers to chat with").
				Description("Use space to toggle selections.").
				Options(options...).
				Validate(func(values []string) error {
					if len(values) == 0 {
						return fmt.Errorf("choose at least one MCP server")
					}
					return nil
				}).
				Value(&c.mcpServers),
		).
			Title("MCP selection").
			Description(description),
	).WithShowHelp(false).WithShowErrors(true)
	c.applyFormWidth()
}

// selectedGraphRefs resolves graph refs from currently selected MCP servers.
func (c *chatSetupScreen) selectedGraphRefs() []string {
	if c == nil || c.service == nil {
		return nil
	}
	selected := map[string]struct{}{}
	for _, id := range c.mcpServers {
		id = strings.TrimSpace(id)
		if id != "" {
			selected[id] = struct{}{}
		}
	}
	if len(selected) == 0 {
		return nil
	}
	refs := map[string]struct{}{}
	for _, instance := range c.service.MCPInstances() {
		if _, ok := selected[strings.TrimSpace(instance.ID)]; !ok {
			continue
		}
		for _, ref := range instance.GraphRefs {
			ref = strings.TrimSpace(ref)
			if ref != "" {
				refs[ref] = struct{}{}
			}
		}
	}
	out := make([]string, 0, len(refs))
	for ref := range refs {
		out = append(out, ref)
	}
	sort.Strings(out)
	return out
}

// formatMCPInstanceLabel renders human-readable MCP server details for selection.
func formatMCPInstanceLabel(instance MCPInstance) string {
	id := strings.TrimSpace(instance.ID)
	listen := strings.TrimSpace(instance.ListenAddr)
	endpoint := strings.TrimSpace(instance.Endpoint)
	if endpoint == "" {
		endpoint = "/mcp"
	}
	base := id
	if listen != "" {
		base = fmt.Sprintf("%s (%s%s)", id, listen, endpoint)
	}
	graphRefs := make([]string, 0, len(instance.GraphRefs))
	for _, ref := range instance.GraphRefs {
		ref = strings.TrimSpace(ref)
		if ref != "" {
			graphRefs = append(graphRefs, ref)
		}
	}
	sort.Strings(graphRefs)
	if len(graphRefs) == 0 {
		return base + " - graphs: <default>"
	}
	return base + " - graphs: " + strings.Join(graphRefs, ", ")
}

func (c *chatSetupScreen) finalizeChat() tea.Cmd {
	if c.store == nil {
		return nil
	}
	c.store.nextID++
	session := &chatSession{
		ID:         fmt.Sprintf("chat-%02d", c.store.nextID),
		Kind:       c.kind,
		MCPServers: append([]string{}, c.mcpServers...),
		GraphRefs:  append([]string{}, c.graphRefs...),
		Provider:   strings.TrimSpace(c.providerRef),
		Model:      strings.TrimSpace(c.model),
		Messages:   []chatMessage{},
		Viewport:   viewport.New(0, 0),
		Guide:      c.guide,
	}
	if c.kind == chatKindGettingStarted {
		session.Title = "Getting started"
		session.Guide = c.guide
	} else {
		session.Title = "Graph chat"
		if len(session.MCPServers) > 0 {
			session.Title = fmt.Sprintf("Graph chat (%s)", strings.Join(session.MCPServers, ","))
		}
	}
	c.store.add(session)
	return showWorkspaceCmd(false)
}

// resetForm rebuilds the current form step to clear completion state.
func (c *chatSetupScreen) resetForm() tea.Cmd {
	c.buildForm()
	if c.form == nil {
		return nil
	}
	return c.form.Init()
}
