// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"sort"
	"strings"

	"github.com/charmbracelet/bubbles/textarea"
	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/glamour"
	"github.com/charmbracelet/huh"
	"github.com/charmbracelet/lipgloss"
)

type chatKind string

const (
	chatKindGraph          chatKind = "graph"
	chatKindGettingStarted chatKind = "getting-started"
)

type chatMessage struct {
	Role    string
	Content string
}

type chatSession struct {
	ID         string
	Title      string
	Kind       chatKind
	GraphRefs  []string
	Provider   string
	Model      string
	Messages   []chatMessage
	Viewport   viewport.Model
	LastRender int
	Guide      string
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

// chatScreen renders chat sessions with a sidebar.
type chatScreen struct {
	service  Service
	store    *chatStore
	textarea textarea.Model
	width    int
	height   int
	focus    chatFocus
	renderer *glamour.TermRenderer
}

type chatFocus int

const (
	chatFocusInput chatFocus = iota
	chatFocusSidebar
)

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

	return &chatScreen{
		service:  service,
		store:    store,
		textarea: ta,
		focus:    chatFocusInput,
	}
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
	c.ensureViewport()
}

func (c *chatScreen) Help() string {
	return "↑/↓ scroll • tab switch pane • enter send • x close chat • b back • q quit"
}

func (c *chatScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	switch msg := msg.(type) {
	case tea.KeyMsg:
		switch msg.String() {
		case "tab":
			if c.focus == chatFocusInput {
				c.focus = chatFocusSidebar
				c.textarea.Blur()
			} else {
				c.focus = chatFocusInput
				c.textarea.Focus()
			}
			return c, nil
		case "up", "k":
			if c.focus == chatFocusSidebar {
				c.store.setActive(c.store.active - 1)
				c.ensureViewport()
				return c, nil
			}
		case "down", "j":
			if c.focus == chatFocusSidebar {
				c.store.setActive(c.store.active + 1)
				c.ensureViewport()
				return c, nil
			}
		case "enter":
			if c.focus == chatFocusInput {
				return c, c.submitMessage()
			}
		case "x":
			if c.focus == chatFocusSidebar && c.store != nil && c.store.activeSession() != nil {
				return c, openModalCmd(newConfirmModal(
					"Close chat?",
					[]string{"Closing a chat removes it from this session."},
					"Close chat",
					"Cancel",
					"close-chat",
				))
			}
		}
	case chatResponseMsg:
		return c, c.handleChatResponse(msg)
	}

	var cmds []tea.Cmd
	if c.focus == chatFocusInput {
		var cmd tea.Cmd
		c.textarea, cmd = c.textarea.Update(msg)
		cmds = append(cmds, cmd)
	}
	session := c.store.activeSession()
	if session != nil {
		var cmd tea.Cmd
		session.Viewport, cmd = session.Viewport.Update(msg)
		cmds = append(cmds, cmd)
	}
	return c, tea.Batch(cmds...)
}

func (c *chatScreen) View() string {
	session := c.store.activeSession()
	if session == nil {
		return "No chats yet. Start a chat from the menu."
	}
	sidebar := c.renderSidebar()
	chat := c.renderChat(session)
	return lipgloss.JoinHorizontal(lipgloss.Top, sidebar, chat)
}

func (c *chatScreen) renderSidebar() string {
	if c.store == nil {
		return ""
	}
	width := 26
	style := lipgloss.NewStyle().Width(width).PaddingRight(1)
	lines := []string{"Chats"}
	for i, session := range c.store.sessions {
		label := session.Title
		if label == "" {
			label = session.ID
		}
		prefix := " "
		if i == c.store.active {
			prefix = ">"
		}
		lines = append(lines, fmt.Sprintf("%s %s", prefix, label))
	}
	lines = append(lines, "", "Processes")
	if c.service == nil {
		lines = append(lines, "- unavailable")
	} else {
		running := false
		for _, instance := range c.service.MCPInstances() {
			running = true
			label := fmt.Sprintf("MCP %s", instance.ID)
			if instance.Status != "" {
				label = fmt.Sprintf("%s (%s)", label, instance.Status)
			}
			lines = append(lines, "- "+label)
		}
		for _, instance := range c.service.InspectInstances() {
			running = true
			label := fmt.Sprintf("Ingest %s", instance.ID)
			if instance.Status != "" {
				label = fmt.Sprintf("%s (%s)", label, instance.Status)
			}
			lines = append(lines, "- "+label)
		}
		if !running {
			lines = append(lines, "- No running jobs")
		}
	}
	return style.Render(strings.Join(lines, "\n"))
}

func (c *chatScreen) renderChat(session *chatSession) string {
	if session == nil {
		return ""
	}
	body := session.Viewport.View()
	input := c.textarea.View()
	gap := "\n\n"
	return lipgloss.NewStyle().PaddingLeft(1).Render(body + gap + input)
}

func (c *chatScreen) ensureViewport() {
	session := c.store.activeSession()
	if session == nil {
		return
	}
	if session.Viewport.Width == 0 {
		session.Viewport = viewport.New(0, 0)
	}
	sidebarWidth := 26
	availableWidth := c.width - sidebarWidth - 1
	if availableWidth < 20 {
		availableWidth = 20
	}
	availableHeight := c.height - c.textarea.Height() - 2
	if availableHeight < 5 {
		availableHeight = 5
	}
	session.Viewport.Width = availableWidth
	session.Viewport.Height = availableHeight
	session.Viewport.MouseWheelEnabled = true
	session.Viewport.MouseWheelDelta = 3
	if c.renderer == nil || session.LastRender != availableWidth {
		renderer, err := glamour.NewTermRenderer(
			glamour.WithAutoStyle(),
			glamour.WithWordWrap(availableWidth-2),
		)
		if err == nil {
			c.renderer = renderer
		}
		session.LastRender = availableWidth
		c.renderSession(session)
	}
}

func (c *chatScreen) submitMessage() tea.Cmd {
	session := c.store.activeSession()
	if session == nil {
		return nil
	}
	content := strings.TrimSpace(c.textarea.Value())
	if content == "" {
		return nil
	}
	c.textarea.Reset()
	session.Messages = append(session.Messages, chatMessage{Role: "user", Content: content})
	c.renderSession(session)
	return c.requestCompletion(session, content)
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
	return func() tea.Msg {
		ctx := context.Background()
		var contextResults []SearchResult
		if session.Kind == chatKindGraph {
			results, err := c.service.SearchContext(ctx, SearchRequest{
				GraphRefs: session.GraphRefs,
				Query:     userMessage,
				Limit:     6,
			})
			if err != nil {
				return chatResponseMsg{SessionID: session.ID, Err: err}
			}
			contextResults = results
		}
		prompt := buildChatPrompt(session, userMessage, contextResults)
		response, err := c.service.ChatCompletion(ctx, ChatRequest{
			ProviderRef: session.Provider,
			Model:       session.Model,
			Prompt:      prompt,
			MaxTokens:   512,
			Temperature: 0.2,
		})
		if err != nil {
			return chatResponseMsg{SessionID: session.ID, Err: err}
		}
		return chatResponseMsg{SessionID: session.ID, Response: response}
	}
}

func (c *chatScreen) handleChatResponse(msg chatResponseMsg) tea.Cmd {
	session := c.store.activeSession()
	if session == nil || session.ID != msg.SessionID {
		return nil
	}
	if msg.Err != nil {
		return openModalCmd(newErrorModal(
			"Chat failed",
			[]string{msg.Err.Error(), "Check your provider API key settings."},
			"chat-error",
		))
	}
	session.Messages = append(session.Messages, chatMessage{Role: "assistant", Content: msg.Response})
	c.renderSession(session)
	return nil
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
		if message.Role == "user" {
			label = "You"
		}
		content := fmt.Sprintf("**%s:**\n\n%s", label, message.Content)
		rendered, err := c.renderer.Render(content)
		if err != nil {
			rendered = content
		}
		chunks = append(chunks, strings.TrimSuffix(rendered, "\n"))
	}
	session.Viewport.SetContent(strings.Join(chunks, "\n\n"))
	session.Viewport.GotoBottom()
}

func (c *chatScreen) closeActive() {
	if c.store == nil {
		return
	}
	c.store.removeActive()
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

func buildChatPrompt(session *chatSession, userMessage string, context []SearchResult) string {
	var builder strings.Builder
	switch session.Kind {
	case chatKindGettingStarted:
		builder.WriteString("You are a helpful guide for Hylla. Use the embedded guide below to answer.\n\n")
		builder.WriteString("Hylla guide:\n")
		builder.WriteString(session.Guide)
		builder.WriteString("\n\n")
	case chatKindGraph:
		builder.WriteString("You are a Hylla graph assistant. Use the context below when helpful.\n\n")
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
				builder.WriteString(fmt.Sprintf("- [%s] %s: %s\n", item.GraphRef, item.FilePath, snippet))
			}
			builder.WriteString("\n")
		}
	}
	builder.WriteString("Conversation:\n")
	for _, message := range session.Messages {
		role := message.Role
		if role == "" {
			role = "User"
		} else {
			role = strings.ToUpper(role[:1]) + role[1:]
		}
		builder.WriteString(fmt.Sprintf("%s: %s\n", role, message.Content))
	}
	builder.WriteString(fmt.Sprintf("User: %s\nAssistant:", userMessage))
	return builder.String()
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
	graphRefs   []string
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
	return "↑/↓ move • enter select • b back • q quit"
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
				return c, c.form.Init()
			}
			return c, c.finalizeChat()
		case 2:
			if len(c.graphRefs) == 0 {
				resetCmd := c.resetForm()
				return c, tea.Batch(
					resetCmd,
					openModalCmd(newErrorModal(
						"Select a graph",
						[]string{"Choose at least one graph for chat."},
						"chat-graph",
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
	return strings.TrimRight(c.form.View(), "\n")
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
	graphs, err := c.service.DgraphGraphOptions(context.Background())
	if err == nil {
		for _, graph := range dedupeGraphOptions(graphs) {
			label := graph.Label
			if strings.TrimSpace(label) == "" {
				label = graph.Name
			}
			options = append(options, huh.NewOption(label, graph.Name))
		}
	}
	description := "Select one or more Dgraph graphs. Return to the main menu to start Dgraph if needed."
	if len(options) == 0 {
		description = "No running Dgraph graphs detected. Start Dgraph from the main menu, then try again."
	}
	c.form = huh.NewForm(
		huh.NewGroup(
			huh.NewMultiSelect[string]().
				Title("Select graphs to chat with").
				Options(options...).
				Value(&c.graphRefs),
		).
			Title("Graph selection").
			Description(description),
	).WithShowHelp(false).WithShowErrors(false)
}

func (c *chatSetupScreen) finalizeChat() tea.Cmd {
	if c.store == nil {
		return nil
	}
	c.store.nextID++
	session := &chatSession{
		ID:        fmt.Sprintf("chat-%02d", c.store.nextID),
		Kind:      c.kind,
		GraphRefs: append([]string{}, c.graphRefs...),
		Provider:  strings.TrimSpace(c.providerRef),
		Model:     strings.TrimSpace(c.model),
		Messages:  []chatMessage{},
		Viewport:  viewport.New(0, 0),
		Guide:     c.guide,
	}
	if c.kind == chatKindGettingStarted {
		session.Title = "Getting started"
		session.Guide = c.guide
	} else {
		session.Title = "Graph chat"
	}
	c.store.add(session)
	return pushScreenCmd(newChatScreen(c.service, c.store))
}

// resetForm rebuilds the current form step to clear completion state.
func (c *chatSetupScreen) resetForm() tea.Cmd {
	c.buildForm()
	if c.form == nil {
		return nil
	}
	return c.form.Init()
}
