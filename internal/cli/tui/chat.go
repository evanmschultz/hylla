// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/charmbracelet/bubbles/list"
	"github.com/charmbracelet/bubbles/spinner"
	"github.com/charmbracelet/bubbles/textarea"
	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/glamour"
	"github.com/charmbracelet/glamour/styles"
	"github.com/charmbracelet/huh"
	"github.com/charmbracelet/lipgloss"
	"github.com/evanmschultz/hylla/internal/core"
)

type chatKind string

const (
	chatKindGraph          chatKind = "graph"
	chatKindGettingStarted chatKind = "getting-started"
	// chatPendingStepLimit caps visible in-flight progress rows.
	chatPendingStepLimit = 4
	// chatPendingTraceLimit caps persisted per-request progress trace rows.
	chatPendingTraceLimit = 48
	// chatStreamMetaPrefix marks non-text streaming metadata chunks.
	chatStreamMetaPrefix = "[hylla-stream:"
	// chatStreamMetaSuffix terminates non-text streaming metadata chunks.
	chatStreamMetaSuffix = "]"
)

type chatMessage struct {
	Role    string
	Content string
}

type chatSession struct {
	ID         string
	Title      string
	Kind       chatKind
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

// chatListItemKind identifies sidebar list entries.
type chatListItemKind int

const (
	// chatListItemChat represents a chat session entry.
	chatListItemChat chatListItemKind = iota
	// chatListItemClose represents the close chat action.
	chatListItemClose
)

// chatListItem models a chat sidebar entry.
type chatListItem struct {
	kind  chatListItemKind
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
	title string
}

// Title returns the list item title.
func (i processListItem) Title() string { return i.title }

// Description returns the list item description.
func (i processListItem) Description() string { return "" }

// FilterValue returns the filter value for list searches.
func (i processListItem) FilterValue() string { return i.title }

// chatScreen renders chat sessions with a sidebar.
type chatScreen struct {
	service  Service
	store    *chatStore
	textarea textarea.Model
	chatList list.Model
	procList list.Model
	width    int
	height   int
	focus    chatFocus
	renderer *glamour.TermRenderer
	sidebarW int
	spinner  spinner.Model
	stream   *chatStreamState
}

type chatFocus int

const (
	chatFocusSidebar chatFocus = iota
	chatFocusViewport
	chatFocusInput
	// chatDefaultMaxTokens is used when chat.max_tokens is unset or invalid.
	chatDefaultMaxTokens = 8192
)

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
		service:  service,
		store:    store,
		textarea: ta,
		chatList: chatList,
		procList: procList,
		focus:    chatFocusInput,
		spinner:  spin,
	}
	screen.syncLists()
	return screen
}

func (c *chatScreen) ID() screenID {
	return screenChat
}

func (c *chatScreen) Init() tea.Cmd {
	return textarea.Blink
}

func (c *chatScreen) SetSize(width, height int) {
	c.width = width
	c.height = height
	c.sidebarW = clampSidebarWidth(width)
	c.resizeLists()
	c.textarea.SetWidth(c.chatInnerWidth())
	c.ensureViewport()
}

func (c *chatScreen) Help() string {
	switch c.focus {
	case chatFocusSidebar:
		return renderHelpLine(c.width, keyUpDownMove, keyEnterSelect, keyTabNext, keyShiftTabPrev, keyEscBack, keyCtrlCQuit)
	case chatFocusViewport:
		return renderHelpLine(c.width, keyUpDownScroll, keyTabNext, keyShiftTabPrev, keyEscBack, keyCtrlCQuit)
	default:
		return renderHelpLine(c.width, keyEnterSend, keyTabNext, keyShiftTabPrev, keyEscBack, keyCtrlCQuit)
	}
}

func (c *chatScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	c.syncProcessList()
	switch msg := msg.(type) {
	case tea.KeyMsg:
		switch msg.String() {
		case "tab":
			c.advanceFocus(1)
			return c, nil
		case "shift+tab":
			c.advanceFocus(-1)
			return c, nil
		case "enter":
			if c.focus == chatFocusInput {
				return c, c.submitMessage()
			}
			if c.focus == chatFocusSidebar {
				return c, c.handleSidebarEnter()
			}
		}
	case spinner.TickMsg:
		if c.hasPendingSession() {
			var cmd tea.Cmd
			c.spinner, cmd = c.spinner.Update(msg)
			return c, cmd
		}
	case chatResponseMsg:
		return c, c.handleChatResponse(msg)
	case chatWorkerEventMsg:
		return c, c.handleChatWorkerEvent(msg)
	case chatWorkerClosedMsg:
		return c, c.handleChatWorkerClosed(msg)
	case chatStreamTickMsg:
		return c, c.handleChatStreamTick()
	}

	var cmds []tea.Cmd
	switch c.focus {
	case chatFocusInput:
		var cmd tea.Cmd
		c.textarea, cmd = c.textarea.Update(msg)
		cmds = append(cmds, cmd)
	case chatFocusSidebar:
		var cmd tea.Cmd
		c.chatList, cmd = c.chatList.Update(msg)
		cmds = append(cmds, cmd)
		c.syncActiveFromList()
	case chatFocusViewport:
		session := c.store.activeSession()
		if session != nil {
			var cmd tea.Cmd
			session.Viewport, cmd = session.Viewport.Update(msg)
			cmds = append(cmds, cmd)
		}
	}
	return c, tea.Batch(cmds...)
}

func (c *chatScreen) View() string {
	sidebar := c.renderSidebar()
	chat := c.renderChat(c.store.activeSession())
	return lipgloss.JoinHorizontal(lipgloss.Top, sidebar, " ", chat)
}

func (c *chatScreen) renderSidebar() string {
	chatView := c.chatList.View()
	procView := c.procList.View()
	chatPanel := paneFrameStyle(c.focus == chatFocusSidebar).Render(strings.TrimRight(chatView, "\n"))
	procPanel := paneFrameStyle(false).Render(strings.TrimRight(procView, "\n"))
	return lipgloss.JoinVertical(
		lipgloss.Left,
		chatPanel,
		"",
		procPanel,
	)
}

func (c *chatScreen) renderChat(session *chatSession) string {
	bodyHeight := c.chatBodyInnerHeight()
	if session == nil {
		body := lipgloss.NewStyle().
			Width(c.chatInnerWidth()).
			Height(bodyHeight).
			Render("No chats yet. Start a chat from the menu.")
		bodyPanel := paneFrameStyle(c.focus == chatFocusViewport).Render(body)
		inputPanel := paneFrameStyle(c.focus == chatFocusInput).Render(strings.TrimRight(c.textarea.View(), "\n"))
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
	inputPanel := paneFrameStyle(c.focus == chatFocusInput).Render(strings.TrimRight(c.textarea.View(), "\n"))
	return lipgloss.JoinVertical(lipgloss.Left, bodyPanel, inputPanel)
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

// sidebarHeights splits available height between chats and process lists.
func (c *chatScreen) sidebarHeights() (int, int) {
	total := c.height
	if total < 10 {
		total = 10
	}
	procHeight := int(float64(total) * 0.3)
	if procHeight < 4 {
		procHeight = 4
	}
	chatHeight := total - procHeight - 1
	if chatHeight < 4 {
		chatHeight = 4
	}
	return chatHeight, procHeight
}

// resizeLists applies the current width/height layout to sidebar lists.
func (c *chatScreen) resizeLists() {
	if c.sidebarW == 0 {
		return
	}
	chatHeight, procHeight := c.sidebarHeights()
	_, frameHeight := chatPaneFrameSize()
	chatInnerHeight := chatHeight - frameHeight
	if chatInnerHeight < 1 {
		chatInnerHeight = 1
	}
	procInnerHeight := procHeight - frameHeight
	if procInnerHeight < 1 {
		procInnerHeight = 1
	}
	sidebarInnerWidth := c.sidebarInnerWidth()
	c.chatList.SetSize(sidebarInnerWidth, chatInnerHeight)
	c.procList.SetSize(sidebarInnerWidth, procInnerHeight)
}

// advanceFocus moves focus forward or backward across chat panes.
func (c *chatScreen) advanceFocus(delta int) {
	order := []chatFocus{chatFocusSidebar, chatFocusViewport, chatFocusInput}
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
	c.focus = next
	if next == chatFocusInput {
		c.textarea.Focus()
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
			items = append(items, chatListItem{kind: chatListItemChat, id: session.ID, title: label})
		}
		if len(items) > 0 {
			items = append(items, chatListItem{kind: chatListItemClose, title: "Close active chat"})
		}
	}
	c.chatList.SetItems(items)
	c.syncListSelection()
}

// syncProcessList rebuilds the process list from active service state.
func (c *chatScreen) syncProcessList() {
	var items []list.Item
	if c.service == nil {
		items = append(items, processListItem{title: "Unavailable"})
	} else {
		for _, instance := range c.service.MCPInstances() {
			label := fmt.Sprintf("MCP %s", instance.ID)
			if instance.Status != "" {
				label = fmt.Sprintf("%s (%s)", label, instance.Status)
			}
			items = append(items, processListItem{title: label})
		}
		for _, instance := range c.service.InspectInstances() {
			label := fmt.Sprintf("Ingest %s", instance.ID)
			if instance.Status != "" {
				label = fmt.Sprintf("%s (%s)", label, instance.Status)
			}
			items = append(items, processListItem{title: label})
		}
	}
	if len(items) == 0 {
		items = append(items, processListItem{title: "No running jobs"})
	}
	c.procList.SetItems(items)
}

// syncActiveFromList updates the active chat based on the list selection.
func (c *chatScreen) syncActiveFromList() {
	item, ok := c.chatList.SelectedItem().(chatListItem)
	if !ok || item.kind != chatListItemChat {
		return
	}
	if c.store == nil {
		return
	}
	if session := c.store.activeSession(); session != nil && session.ID == item.id {
		return
	}
	c.store.setActiveByID(item.id)
	c.ensureViewport()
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
		if !ok || chatItem.kind != chatListItemChat {
			continue
		}
		if chatItem.id == active.ID {
			c.chatList.Select(idx)
			return
		}
	}
}

// handleSidebarEnter triggers actions from the sidebar selection.
func (c *chatScreen) handleSidebarEnter() tea.Cmd {
	item, ok := c.chatList.SelectedItem().(chatListItem)
	if !ok {
		return nil
	}
	if item.kind != chatListItemClose {
		return nil
	}
	if c.store == nil || c.store.activeSession() == nil {
		return nil
	}
	return openModalCmd(newConfirmModal(
		"Close chat?",
		[]string{"Closing a chat removes it from this session."},
		"Close chat",
		"Cancel",
		"close-chat",
	))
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
	if session.Viewport.Width == 0 {
		session.Viewport = viewport.New(0, 0)
	}
	frameWidth, _ := chatPaneFrameSize()
	availableWidth := c.chatInnerWidth()
	availableHeight := c.chatBodyInnerHeight() - c.pendingMetaLines(session)
	if availableHeight < 3 {
		availableHeight = 3
	}
	session.Viewport.Width = availableWidth
	session.Viewport.Height = availableHeight
	session.Viewport.MouseWheelEnabled = true
	session.Viewport.MouseWheelDelta = 3
	if c.renderer == nil || session.LastRender != availableWidth {
		wrapWidth := availableWidth - frameWidth/2
		if wrapWidth < 16 {
			wrapWidth = 16
		}
		renderer, err := glamour.NewTermRenderer(
			glamour.WithStandardStyle(styles.DarkStyle),
			glamour.WithWordWrap(wrapWidth),
		)
		if err == nil {
			c.renderer = renderer
		}
		session.LastRender = availableWidth
	}
}

// chatBodyInnerHeight returns the available content height for the message viewport + pending rows.
func (c *chatScreen) chatBodyInnerHeight() int {
	if c == nil {
		return 5
	}
	_, frameHeight := chatPaneFrameSize()
	inputInnerHeight := lipgloss.Height(strings.TrimRight(c.textarea.View(), "\n"))
	if inputInnerHeight < c.textarea.Height() {
		inputInnerHeight = c.textarea.Height()
	}
	inputOuterHeight := inputInnerHeight + frameHeight
	bodyOuterHeight := c.height - inputOuterHeight
	minBodyOuter := frameHeight + 5
	if bodyOuterHeight < minBodyOuter {
		bodyOuterHeight = minBodyOuter
	}
	bodyInnerHeight := bodyOuterHeight - frameHeight
	if bodyInnerHeight < 5 {
		bodyInnerHeight = 5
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
				Progress: func(progress MCPChatProgress) {
					c.emitChatWorkerProgress(events, progress)
				},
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
	if c.renderer == nil {
		return
	}
	var chunks []string
	for _, message := range session.Messages {
		label := "Assistant"
		switch message.Role {
		case "user":
			label = "You"
		case "progress":
			label = "Planner"
		}
		content := fmt.Sprintf("**%s:**\n\n%s", label, message.Content)
		rendered, err := c.renderer.Render(content)
		if err != nil {
			c.logWarn("tui chat markdown render fallback", "session_id", session.ID, "err", err)
			rendered = content
		}
		chunks = append(chunks, strings.TrimSuffix(rendered, "\n"))
	}
	session.Viewport.SetContent(strings.Join(chunks, "\n\n"))
	session.Viewport.GotoBottom()
	c.logDebug("tui chat viewport rendered", "session_id", session.ID, "messages", len(session.Messages), "viewport_chars", len(session.Viewport.View()))
}

// chatPaneFrameSize returns horizontal and vertical frame costs for chat panes.
func chatPaneFrameSize() (int, int) {
	style := paneFrameStyle(false)
	return style.GetHorizontalFrameSize(), style.GetVerticalFrameSize()
}

func (c *chatScreen) closeActive() {
	if c.store == nil {
		return
	}
	c.store.removeActive()
	c.syncLists()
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

// warnLogWriter captures optional warning logging capabilities from the service adapter.
type warnLogWriter interface {
	Warn(message string, kv ...any)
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
	return screenChatMenu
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
				return c, replaceScreenCmd(newChatMenu(c.service, c.store, c.guide))
			}
			c.step = 1
			c.buildModelForm()
			return c, c.form.Init()
		case 1:
			if strings.TrimSpace(c.model) == "custom" || strings.TrimSpace(c.model) == "" {
				c.model = strings.TrimSpace(c.customModel)
			}
			if c.kind == chatKindGraph {
				c.step = 2
				c.buildGraphForm()
				if c.mcpCount == 0 {
					return c, tea.Batch(
						replaceScreenCmd(newChatMenu(c.service, c.store, c.guide)),
						openModalCmd(newErrorModal(
							"MCP server required",
							[]string{
								"Graph chat needs a running MCP server.",
								"Start one from the main menu: Run/manage MCP server.",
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
	defaultRef := strings.TrimSpace(config.Chat.ProviderRef)
	if defaultRef == "" {
		defaultRef = strings.TrimSpace(config.Enrichment.ProviderRef)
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
	models := modelsForProvider(c.service.Config(), c.providerRef)
	defaultModel := strings.TrimSpace(c.service.Config().Chat.Model)
	if defaultModel == "" {
		defaultModel = strings.TrimSpace(c.service.Config().Enrichment.Model)
	}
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
		return
	}
	options := make([]huh.Option[string], 0, len(models)+1)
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
	return replaceScreenCmd(newChatScreen(c.service, c.store))
}

// resetForm rebuilds the current form step to clear completion state.
func (c *chatSetupScreen) resetForm() tea.Cmd {
	c.buildForm()
	if c.form == nil {
		return nil
	}
	return c.form.Init()
}
