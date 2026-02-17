// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/cli/tui"
	"github.com/evanmschultz/hylla/internal/core"
	mcpclient "github.com/mark3labs/mcp-go/client"
	"github.com/mark3labs/mcp-go/mcp"
)

const (
	// tuiMCPStartTimeout bounds MCP startup preflight to keep the UI responsive.
	tuiMCPStartTimeout = 20 * time.Second
	// tuiMCPChatPlannerDefaultOutputTokens is used when chat max_tokens is unset.
	tuiMCPChatPlannerDefaultOutputTokens = core.DefaultChatMaxTokens
	// tuiMCPChatPlannerStepBonusCap limits dynamic per-session planner step bonus.
	tuiMCPChatPlannerStepBonusCap = 8
	// tuiMCPChatPlannerAbsoluteStepCap bounds planner expansion for safety.
	tuiMCPChatPlannerAbsoluteStepCap = 40
	// tuiMCPChatToolHistoryLimit caps serialized tool history length in planner prompts.
	tuiMCPChatToolHistoryLimit = 8000
	// tuiMCPChatFinalSynthesisHistoryLimit caps serialized tool history in fallback final synthesis prompts.
	tuiMCPChatFinalSynthesisHistoryLimit = 12000
	// tuiMCPChatKeywordLimit caps initial keyword hits gathered for graph chat evidence.
	tuiMCPChatKeywordLimit = 12
	// tuiMCPChatNodeFullTargets caps node expansion calls per graph to control prompt size.
	tuiMCPChatNodeFullTargets = 3
	// tuiMCPChatRepoOverviewTargets caps repo overview calls per graph.
	tuiMCPChatRepoOverviewTargets = 2
	// tuiMCPChatNodeFullLimit caps reverse edges returned by node.full follow-up calls.
	tuiMCPChatNodeFullLimit = 8
	// tuiMCPChatRepoOverviewLimit caps examples returned by repo.overview follow-up calls.
	tuiMCPChatRepoOverviewLimit = 4
	// tuiMCPChatToolOutputLimit caps rendered tool payload size injected into the prompt.
	tuiMCPChatToolOutputLimit = 4000
	// tuiMCPChatSessionHistoryLimit caps persisted per-session MCP tool records reused across turns.
	tuiMCPChatSessionHistoryLimit = 96
	// tuiMCPChatSessionHistoryMapLimit caps total persisted MCP chat sessions.
	tuiMCPChatSessionHistoryMapLimit = 64
)

// tuiService adapts Runner behavior for the Bubble Tea TUI.
type tuiService struct {
	runner  *Runner
	session *tuiSession
	// mcpToolHistoryBySession stores per-chat MCP tool execution evidence for multi-turn continuity.
	mcpToolHistoryMu        sync.Mutex
	mcpToolHistoryBySession map[string][]mcpToolExecutionRecord
}

// mcpToolClient captures the MCP client operations used by graph chat.
type mcpToolClient interface {
	// Start initializes the transport.
	Start(ctx context.Context) error
	// Initialize negotiates protocol capabilities.
	Initialize(ctx context.Context, request mcp.InitializeRequest) (*mcp.InitializeResult, error)
	// ListTools discovers tools provided by the server.
	ListTools(ctx context.Context, request mcp.ListToolsRequest) (*mcp.ListToolsResult, error)
	// CallTool executes an MCP tool call.
	CallTool(ctx context.Context, request mcp.CallToolRequest) (*mcp.CallToolResult, error)
	// Close releases transport resources.
	Close() error
}

var newMCPToolClient = func(baseURL string) (mcpToolClient, error) {
	return mcpclient.NewStreamableHttpClient(baseURL)
}

// tuiChatCompletion executes one chat completion request and is overrideable in tests.
var tuiChatCompletion = func(s *tuiService, ctx context.Context, req tui.ChatRequest) (string, error) {
	return s.ChatCompletion(ctx, req)
}

// summaryStreamingPort describes enrichment providers that can stream text deltas.
type summaryStreamingPort interface {
	// SummarizeStream streams one summary response while yielding text deltas.
	SummarizeStream(ctx context.Context, req core.SummaryRequest, onDelta func(string) error) (core.SummaryResult, error)
}

// tuiSession tracks running MCP servers and ingest jobs for the TUI.
type tuiSession struct {
	runner             *Runner
	mcpInstances       []*mcpInstance
	nextMCPID          int
	inspectRuns        []*inspectInstance
	nextInspectID      int
	graphAddrOverrides map[string]string
}

// inspectInstance tracks a running inspect job.
type inspectInstance struct {
	ID        string
	StartedAt time.Time
	Logs      *logBuffer
	Done      chan error
}

// newTUIService constructs a TUI service adapter.
func newTUIService(runner *Runner) *tuiService {
	return &tuiService{
		runner: runner,
		session: &tuiSession{
			runner:             runner,
			graphAddrOverrides: map[string]string{},
		},
		mcpToolHistoryBySession: map[string][]mcpToolExecutionRecord{},
	}
}

// logInfo emits an info log when the runner logger is configured.
func (s *tuiService) logInfo(message string, kv ...any) {
	if s == nil || s.runner == nil || s.runner.logger == nil {
		return
	}
	s.runner.logger.Info(message, kv...)
}

// logDebug emits a debug log when the runner logger is configured.
func (s *tuiService) logDebug(message string, kv ...any) {
	if s == nil || s.runner == nil || s.runner.logger == nil {
		return
	}
	s.runner.logger.Debug(message, kv...)
}

// logWarn emits a warning log when the runner logger is configured.
func (s *tuiService) logWarn(message string, kv ...any) {
	if s == nil || s.runner == nil || s.runner.logger == nil {
		return
	}
	s.runner.logger.Warn(message, kv...)
}

// Debug emits a debug log line for TUI screen-level instrumentation.
func (s *tuiService) Debug(message string, kv ...any) {
	s.logDebug(message, kv...)
}

// Warn emits a warning log line for TUI screen-level instrumentation.
func (s *tuiService) Warn(message string, kv ...any) {
	s.logWarn(message, kv...)
}

// Config returns the resolved configuration.
func (s *tuiService) Config() core.Config {
	if s == nil || s.runner == nil {
		return core.Config{}
	}
	return s.runner.config
}

// ListDgraphContainers returns Docker status for Dgraph containers.
func (s *tuiService) ListDgraphContainers(ctx context.Context) ([]tui.DgraphContainer, error) {
	statuses, err := listDgraphContainersFn(ctx)
	if err != nil {
		return nil, err
	}
	containers := make([]tui.DgraphContainer, 0, len(statuses))
	for _, status := range statuses {
		containers = append(containers, tui.DgraphContainer{
			Name:   status.Name,
			Status: status.Status,
			Ports:  formatDgraphPorts(status.Ports),
		})
	}
	return containers, nil
}

// StartDgraph launches a Dgraph Docker container.
func (s *tuiService) StartDgraph(ctx context.Context, opts tui.DgraphStartOptions) error {
	if s == nil || s.runner == nil {
		return fmt.Errorf("tui service is not initialized")
	}
	s.logInfo("tui dgraph start requested", "name", opts.Name, "grpc_port", opts.GRPCPort, "http_port", opts.HTTPPort, "image", opts.Image, "volume", opts.Volume)
	options := dgraphStartOptions{
		Enabled:  true,
		Name:     strings.TrimSpace(opts.Name),
		GRPCPort: opts.GRPCPort,
		HTTPPort: opts.HTTPPort,
		Image:    strings.TrimSpace(opts.Image),
		Volume:   strings.TrimSpace(opts.Volume),
	}
	if err := s.runner.runDgraphStart(ctx, options); err != nil {
		return err
	}
	s.refreshDgraphOverrides(ctx)
	return nil
}

// DgraphDefaults returns the default Dgraph Docker settings.
func (s *tuiService) DgraphDefaults() tui.DgraphStartOptions {
	normalized, err := normalizeDgraphDockerOptions(dgraphDockerOptions{})
	if err != nil {
		return tui.DgraphStartOptions{}
	}
	return tui.DgraphStartOptions{
		Name:     normalized.Name,
		GRPCPort: normalized.GRPCPort,
		HTTPPort: normalized.HTTPPort,
		Image:    normalized.Image,
		Volume:   normalized.Volume,
	}
}

// DgraphGraphOptions returns Dgraph graph options for selection.
func (s *tuiService) DgraphGraphOptions(ctx context.Context) ([]tui.GraphOption, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	return s.dgraphGraphOptions(ctx)
}

// MCPGraphOptions returns graph options suitable for MCP selection.
func (s *tuiService) MCPGraphOptions(ctx context.Context) ([]tui.GraphOption, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	// TODO: expose non-dgraph graphs when remote backends are supported in the TUI.
	return s.dgraphGraphOptions(ctx)
}

func (s *tuiService) dgraphGraphOptions(ctx context.Context) ([]tui.GraphOption, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	config := s.runner.config
	options := map[string]tui.GraphOption{}
	seenAddrs := map[string]struct{}{}
	addOption := func(name string, addr string) {
		name = strings.TrimSpace(name)
		addr = strings.TrimSpace(addr)
		if name == "" || addr == "" {
			return
		}
		if !isValidDgraphAddr(addr) {
			return
		}
		if _, ok := seenAddrs[addr]; ok {
			return
		}
		if _, ok := options[name]; ok {
			return
		}
		seenAddrs[addr] = struct{}{}
		options[name] = tui.GraphOption{
			Name:    name,
			Label:   fmt.Sprintf("%s (dgraph %s)", name, addr),
			Backend: "dgraph",
			Addr:    addr,
		}
	}

	overrides := s.refreshDgraphOverrides(ctx)
	runningAddrs := map[string]struct{}{}
	for _, addr := range overrides {
		if !isValidDgraphAddr(addr) {
			continue
		}
		runningAddrs[addr] = struct{}{}
	}
	allowAddr := func(addr string) bool {
		if len(runningAddrs) == 0 {
			return false
		}
		_, ok := runningAddrs[addr]
		return ok
	}
	hasLocal := false
	for name, graph := range config.Graphs {
		if graphBackend(graph) != "dgraph" {
			continue
		}
		if name == "local" {
			hasLocal = true
		}
		addr := strings.TrimSpace(graph.Addr)
		if addr == "" {
			addr = strings.TrimSpace(config.Dgraph.Addr)
		}
		if allowAddr(addr) {
			addOption(name, addr)
		}
	}
	if !hasLocal {
		addr := strings.TrimSpace(config.Dgraph.Addr)
		if allowAddr(addr) {
			addOption("local", addr)
		}
	}
	for name, addr := range overrides {
		addOption(name, addr)
	}

	result := make([]tui.GraphOption, 0, len(options))
	for _, option := range options {
		result = append(result, option)
	}
	sort.Slice(result, func(i, j int) bool {
		return result[i].Name < result[j].Name
	})
	return result, nil
}

func (s *tuiService) refreshDgraphOverrides(ctx context.Context) map[string]string {
	if s == nil || s.session == nil || s.runner == nil {
		return nil
	}
	overrides := map[string]string{}
	statuses, err := listDgraphContainersFn(ctx)
	if err == nil {
		for _, status := range statuses {
			if !isDgraphContainerRunning(status.Status) {
				continue
			}
			addr := dgraphAddrFromPorts(status.Ports)
			if strings.TrimSpace(addr) == "" {
				continue
			}
			overrides[status.Name] = addr
		}
	}
	s.session.graphAddrOverrides = overrides
	s.mergeGraphOverrides(overrides)
	return overrides
}

// isDgraphContainerRunning reports whether a Docker status string indicates the container is running.
func isDgraphContainerRunning(status string) bool {
	status = strings.TrimSpace(status)
	if status == "" {
		return false
	}
	return strings.HasPrefix(strings.ToLower(status), "up")
}

// isValidDgraphAddr reports whether a Dgraph address is parseable as host:port.
func isValidDgraphAddr(addr string) bool {
	_, _, err := dgraphHostPort(addr)
	return err == nil
}

func (s *tuiService) mergeGraphOverrides(overrides map[string]string) {
	if s == nil || s.runner == nil || len(overrides) == 0 {
		return
	}
	if s.runner.config.Graphs == nil {
		s.runner.config.Graphs = core.GraphRegistry{}
	}
	for name, addr := range overrides {
		name = strings.TrimSpace(name)
		addr = strings.TrimSpace(addr)
		if name == "" || addr == "" {
			continue
		}
		graph, ok := s.runner.config.Graphs[name]
		if ok && graphBackend(graph) != "dgraph" {
			continue
		}
		graph.Backend = "dgraph"
		graph.Addr = addr
		s.runner.config.Graphs[name] = graph
	}
}

// StartMCP launches an MCP server and returns instance metadata.
func (s *tuiService) StartMCP(ctx context.Context, opts tui.MCPOptions) (*tui.MCPInstance, error) {
	if s == nil || s.session == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	if ctx == nil {
		ctx = context.Background()
	}
	if _, hasDeadline := ctx.Deadline(); !hasDeadline {
		startCtx, cancel := context.WithTimeout(ctx, tuiMCPStartTimeout)
		defer cancel()
		ctx = startCtx
	}
	s.logInfo("tui mcp start requested", "listen_addr", opts.ListenAddr, "endpoint", opts.Endpoint, "graph_refs", opts.GraphRefs, "start_dgraph", opts.StartDgraph)
	s.logDebug("tui mcp start phase", "phase", "discover_graphs")
	s.refreshDgraphOverrides(ctx)
	options := mcpOptions{
		Transport:    "streamablehttp",
		ListenAddr:   strings.TrimSpace(opts.ListenAddr),
		EndpointPath: strings.TrimSpace(opts.Endpoint),
		GraphRefs:    append([]string{}, opts.GraphRefs...),
		DgraphStart: dgraphStartOptions{
			Enabled:  opts.StartDgraph,
			Name:     strings.TrimSpace(opts.Dgraph.Name),
			GRPCPort: opts.Dgraph.GRPCPort,
			HTTPPort: opts.Dgraph.HTTPPort,
			Image:    strings.TrimSpace(opts.Dgraph.Image),
			Volume:   strings.TrimSpace(opts.Dgraph.Volume),
		},
	}
	requestedListenAddr := normalizedMCPListenAddr(options.ListenAddr)
	requestedEndpoint := normalizedMCPEndpoint(options.EndpointPath)
	if running := s.findRunningMCPInstanceByEndpoint(requestedListenAddr, requestedEndpoint); running != nil {
		return nil, fmt.Errorf("mcp server %q is already running at %s%s", running.ID, running.ListenAddr, running.Endpoint)
	}
	s.session.nextMCPID++
	instanceID := fmt.Sprintf("mcp-%02d", s.session.nextMCPID)
	logs := newLogBuffer(2000)
	writer, logCloser, err := CombineLogOutputs(logs, s.runner.config.CLI.LogFile)
	if err != nil {
		return nil, err
	}
	log := logger.New(writer)
	log.SetPrefix(instanceID)
	s.logDebug("tui mcp start phase", "phase", "build_runtime", "instance_id", instanceID)
	type runtimeResult struct {
		runtime *mcpRuntime
		err     error
	}
	runtimeCh := make(chan runtimeResult, 1)
	go func() {
		runtime, runErr := s.runner.buildMCPRuntime(ctx, options, log)
		runtimeCh <- runtimeResult{runtime: runtime, err: runErr}
	}()
	var runtime *mcpRuntime
	select {
	case <-ctx.Done():
		if logCloser != nil {
			_ = logCloser.Close()
		}
		s.logWarn("tui mcp start failed", "phase", "build_runtime", "instance_id", instanceID, "err", ctx.Err())
		return nil, fmt.Errorf("mcp startup timed out during runtime setup: %w", ctx.Err())
	case result := <-runtimeCh:
		runtime = result.runtime
		err = result.err
	}
	if err != nil {
		if logCloser != nil {
			_ = logCloser.Close()
		}
		mappedErr := mapDgraphUnavailable(err)
		s.logWarn("tui mcp start failed", "phase", "build_runtime", "instance_id", instanceID, "err", mappedErr)
		return nil, fmt.Errorf("mcp startup failed during runtime setup: %w", mappedErr)
	}
	if err := ensureTCPAddrAvailable(runtime.listenAddr); err != nil {
		if logCloser != nil {
			_ = logCloser.Close()
		}
		if running := s.findRunningMCPInstanceByEndpoint(runtime.listenAddr, runtime.endpoint); running != nil {
			return nil, fmt.Errorf("mcp server %q is already running at %s%s", running.ID, running.ListenAddr, running.Endpoint)
		}
		s.logWarn("tui mcp start failed", "phase", "bind_listen", "instance_id", instanceID, "listen_addr", runtime.listenAddr, "err", err)
		return nil, fmt.Errorf("mcp startup failed during listen address check: %w", err)
	}
	errCh := make(chan error, 1)
	s.logDebug("tui mcp start phase", "phase", "serve", "instance_id", instanceID, "listen_addr", runtime.listenAddr, "endpoint", runtime.endpoint)
	go func() {
		serveErr := runtime.httpServer.Start(runtime.listenAddr)
		if serveErr != nil && !errors.Is(serveErr, http.ErrServerClosed) && !errors.Is(serveErr, context.Canceled) {
			log.Warn("tui mcp server exited", "instance_id", instanceID, "listen_addr", runtime.listenAddr, "err", serveErr)
		} else if serveErr != nil {
			log.Info("tui mcp server exited", "instance_id", instanceID, "listen_addr", runtime.listenAddr)
		} else {
			log.Info("tui mcp server exited", "instance_id", instanceID, "listen_addr", runtime.listenAddr)
		}
		errCh <- serveErr
	}()
	instance := &mcpInstance{
		ID:         instanceID,
		Options:    options,
		ListenAddr: runtime.listenAddr,
		Endpoint:   runtime.endpoint,
		StartedAt:  time.Now(),
		Logs:       logs,
		logger:     log,
		logCloser:  logCloser,
		errCh:      errCh,
		server:     runtime.httpServer,
	}
	s.session.mcpInstances = append(s.session.mcpInstances, instance)
	s.logInfo("tui mcp started", "instance_id", instanceID, "listen_addr", runtime.listenAddr, "endpoint", runtime.endpoint, "graph_refs", instance.Options.GraphRefs)
	return &tui.MCPInstance{
		ID:         instance.ID,
		ListenAddr: instance.ListenAddr,
		Endpoint:   instance.Endpoint,
		GraphRefs:  append([]string{}, instance.Options.GraphRefs...),
		StartedAt:  instance.StartedAt,
		Status:     instance.status(),
		Logs:       instance.Logs,
	}, nil
}

// normalizedMCPListenAddr resolves MCP listen defaults used for deduplicating in-session instances.
func normalizedMCPListenAddr(value string) string {
	value = strings.TrimSpace(value)
	if value == "" {
		return ":8090"
	}
	return value
}

// normalizedMCPEndpoint resolves MCP endpoint defaults used for deduplicating in-session instances.
func normalizedMCPEndpoint(value string) string {
	value = "/" + strings.TrimLeft(strings.TrimSpace(value), "/")
	if value == "/" {
		return "/mcp"
	}
	return value
}

// findRunningMCPInstanceByEndpoint returns a running instance matching listen and endpoint values.
func (s *tuiService) findRunningMCPInstanceByEndpoint(listenAddr string, endpoint string) *mcpInstance {
	if s == nil || s.session == nil {
		return nil
	}
	listenAddr = normalizedMCPListenAddr(listenAddr)
	endpoint = normalizedMCPEndpoint(endpoint)
	for _, instance := range s.session.mcpInstances {
		if instance == nil || instance.isStopped() {
			continue
		}
		if normalizedMCPListenAddr(instance.ListenAddr) == listenAddr && normalizedMCPEndpoint(instance.Endpoint) == endpoint {
			return instance
		}
	}
	return nil
}

// StopMCP stops a running MCP server instance.
func (s *tuiService) StopMCP(ctx context.Context, id string) error {
	if s == nil || s.session == nil {
		return fmt.Errorf("tui service is not initialized")
	}
	for _, instance := range s.session.mcpInstances {
		if instance == nil {
			continue
		}
		if instance.ID == id {
			s.logInfo("tui mcp stop requested", "instance_id", id)
			return instance.stop(ctx)
		}
	}
	return fmt.Errorf("mcp instance %q not found", id)
}

// MCPInstances returns running MCP servers.
func (s *tuiService) MCPInstances() []tui.MCPInstance {
	if s == nil || s.session == nil {
		return nil
	}
	instances := make([]tui.MCPInstance, 0, len(s.session.mcpInstances))
	for _, instance := range s.session.mcpInstances {
		if instance == nil {
			continue
		}
		instances = append(instances, tui.MCPInstance{
			ID:         instance.ID,
			ListenAddr: instance.ListenAddr,
			Endpoint:   instance.Endpoint,
			GraphRefs:  append([]string{}, instance.Options.GraphRefs...),
			StartedAt:  instance.StartedAt,
			Status:     instance.status(),
			Logs:       instance.Logs,
		})
	}
	return instances
}

// MCPChatCompletion executes graph chat by calling MCP search tools on selected servers,
// then sending the tool output to the configured chat model.
func (s *tuiService) MCPChatCompletion(ctx context.Context, req tui.MCPChatRequest) (string, error) {
	if s == nil || s.runner == nil || s.session == nil {
		return "", fmt.Errorf("tui service is not initialized")
	}
	instanceIDs := dedupeStringList(req.InstanceIDs)
	if len(instanceIDs) == 0 {
		return "", fmt.Errorf("no MCP server selected for graph chat")
	}
	query := strings.TrimSpace(req.Query)
	if query == "" {
		return "", fmt.Errorf("chat query is empty")
	}
	s.logDebug("tui mcp chat requested", "instance_ids", instanceIDs, "query_len", len(query))
	prompt := strings.TrimSpace(req.Prompt)
	if prompt == "" {
		prompt = query
	}
	answer, err := s.runMCPToolLoop(ctx, req, instanceIDs, prompt)
	if err != nil {
		s.logWarn("tui mcp tool loop failed", "err", err)
		return "", fmt.Errorf("graph chat tool loop failed: %w", err)
	}
	return answer, nil
}

// mcpToolSession holds a connected MCP client and discovered tool definitions.
type mcpToolSession struct {
	InstanceID string
	ListenAddr string
	Endpoint   string
	Client     mcpToolClient
	Tools      map[string]mcp.Tool
}

// mcpToolCatalogEntry describes one tool endpoint surfaced to the planner.
type mcpToolCatalogEntry struct {
	InstanceID  string         `json:"instance_id"`
	ToolName    string         `json:"tool_name"`
	Description string         `json:"description,omitempty"`
	InputSchema map[string]any `json:"input_schema,omitempty"`
}

// mcpToolCallPlan captures one planned MCP tool invocation emitted by the planner.
type mcpToolCallPlan struct {
	InstanceID string         `json:"instance_id"`
	ToolName   string         `json:"tool_name"`
	Arguments  map[string]any `json:"arguments"`
}

// mcpToolPlannerResponse captures one planner step from the model.
type mcpToolPlannerResponse struct {
	Action         string            `json:"action"`
	Response       string            `json:"response"`
	ToolCalls      []mcpToolCallPlan `json:"tool_calls"`
	StepBudgetHint *int              `json:"step_budget_hint,omitempty"`
}

// mcpToolExecutionRecord stores executed MCP calls and outputs for iterative planning.
type mcpToolExecutionRecord struct {
	Step      int            `json:"step"`
	Instance  string         `json:"instance_id"`
	ToolName  string         `json:"tool_name"`
	Arguments map[string]any `json:"arguments"`
	Output    string         `json:"output,omitempty"`
	Error     string         `json:"error,omitempty"`
}

// mcpRepoListRow captures one repo row returned by hylla.repo.list for direct answers.
type mcpRepoListRow struct {
	InstanceID string
	GraphRef   string
	RepoRef    string
	Source     string
}

// runMCPToolLoop executes iterative MCP tool planning and calls until the model returns a final answer.
func (s *tuiService) runMCPToolLoop(
	ctx context.Context,
	req tui.MCPChatRequest,
	instanceIDs []string,
	conversation string,
) (string, error) {
	sessions, err := s.openMCPToolSessions(ctx, instanceIDs)
	if err != nil {
		return "", err
	}
	defer closeMCPToolSessions(sessions)
	catalog := buildMCPToolCatalog(sessions)
	if len(catalog) == 0 {
		return "", fmt.Errorf("selected MCP servers expose no tools")
	}
	sessionID := strings.TrimSpace(req.SessionID)
	history := s.loadMCPToolHistory(sessionID)
	stepBudget := s.mcpPlannerStepBudget(len(catalog), req.Query, conversation, len(history))
	hardStepCap := s.mcpPlannerHardStepCap(stepBudget)
	toolCallLimit := s.mcpPlannerToolCallLimit()
	noProgressLimit := s.mcpPlannerNoProgressLimit()
	plannerSchema := mcpToolPlannerSchema()
	if history == nil {
		history = make([]mcpToolExecutionRecord, 0, stepBudget*toolCallLimit)
	}
	if sessionID != "" {
		defer func() {
			s.saveMCPToolHistory(sessionID, history)
		}()
	}
	seenCallSignatures := map[string]struct{}{}
	for _, record := range history {
		signature := plannerToolCallSignature(mcpToolCallPlan{
			InstanceID: strings.TrimSpace(record.Instance),
			ToolName:   strings.TrimSpace(record.ToolName),
			Arguments:  cloneMCPArguments(record.Arguments),
		})
		seenCallSignatures[signature] = struct{}{}
	}
	noProgressSteps := 0
	plannerFeedback := ""
	progressStep := 0
	emitProgress := func(plannerStep int, stage string, detail string, instanceID string, toolName string) {
		progressStep++
		detail = strings.TrimSpace(detail)
		if detail == "" {
			detail = stage
		}
		if stage == "plan" && plannerStep > 0 && stepBudget > 0 {
			detail = fmt.Sprintf("Step %d: %s (planner %d/%d)", progressStep, detail, plannerStep, stepBudget)
		} else {
			detail = fmt.Sprintf("Step %d: %s", progressStep, detail)
		}
		emitMCPChatProgress(req, tui.MCPChatProgress{
			Step:       progressStep,
			StepMax:    stepBudget,
			Stage:      stage,
			InstanceID: instanceID,
			ToolName:   toolName,
			Detail:     detail,
		})
	}
	if response, handled, err := s.tryHandleDeterministicMCPIntent(ctx, req, instanceIDs, sessions, &history, &progressStep); handled {
		return response, err
	}
	for step := 1; step <= stepBudget; step++ {
		if step > hardStepCap {
			break
		}
		emitProgress(step, "plan", "planning tool actions", "", "")
		plannerPrompt := buildMCPPlannerPrompt(catalog, history, conversation, plannerFeedback)
		plannerFeedback = ""
		maxTokens := req.MaxTokens
		if maxTokens <= 0 {
			maxTokens = tuiMCPChatPlannerDefaultOutputTokens
		}
		planText, err := s.runPlannerCompletion(ctx, req, plannerPrompt, maxTokens, &plannerSchema, false)
		if err != nil {
			emitProgress(step, "retry", "planner completion failed; retrying", "", "")
			plannerFeedback = fmt.Sprintf("Planner completion failed: %v. Return valid planner JSON or the complete final user answer now.", err)
			noProgressSteps++
			if noProgressSteps >= noProgressLimit {
				break
			}
			continue
		}
		plan, err := decodeMCPToolPlannerResponse(planText)
		if err != nil {
			s.logWarn("tui mcp planner response parse failed; retrying plain-text planner completion", "err", err, "step", step)
			retryText, retryErr := s.runPlannerCompletion(ctx, req, plannerPrompt, maxTokens, nil, false)
			if retryErr != nil {
				fallback := strings.TrimSpace(extractPlannerFinalText(planText))
				if fallback != "" && !plannerFinalResponseNeedsRetry(fallback) {
					emitProgress(step, "final", "drafting final answer", "", "")
					return s.resolvePlannerFinalAnswer(
						ctx,
						req,
						catalog,
						history,
						conversation,
						"planner parse failed; falling back to extracted final",
						fallback,
					)
				}
				emitProgress(step, "retry", "planner response parse failed; retrying", "", "")
				plannerFeedback = "Your previous response could not be parsed. Return valid planner JSON or the complete final user answer now."
				noProgressSteps++
				if noProgressSteps >= noProgressLimit {
					break
				}
				continue
			}
			plan, err = decodeMCPToolPlannerResponse(retryText)
			if err != nil {
				fallback := strings.TrimSpace(extractPlannerFinalText(retryText))
				if fallback == "" {
					fallback = strings.TrimSpace(extractPlannerFinalText(planText))
				}
				if fallback != "" && !plannerFinalResponseNeedsRetry(fallback) {
					emitProgress(step, "final", "drafting final answer", "", "")
					return s.resolvePlannerFinalAnswer(
						ctx,
						req,
						catalog,
						history,
						conversation,
						"planner returned invalid JSON; falling back to extracted final",
						fallback,
					)
				}
				emitProgress(step, "retry", "planner returned invalid JSON; retrying", "", "")
				plannerFeedback = "Your previous response was invalid planner JSON. Return valid planner JSON or the complete final answer now."
				noProgressSteps++
				if noProgressSteps >= noProgressLimit {
					break
				}
				continue
			}
		}
		stepBudget = plannerStepBudgetFromHint(stepBudget, hardStepCap, step, plan.StepBudgetHint)
		if plan.Action == "final" {
			final := strings.TrimSpace(plan.Response)
			if final != "" {
				if plannerFinalResponseNeedsRetry(final) {
					emitProgress(step, "retry", "planner returned a placeholder final; retrying", "", "")
					plannerFeedback = "Your previous final response was rejected because it was a placeholder/progress note. Return the complete final answer now."
					continue
				}
				emitProgress(step, "final", "drafting final answer", "", "")
				return s.resolvePlannerFinalAnswer(
					ctx,
					req,
					catalog,
					history,
					conversation,
					"planner selected final response",
					final,
				)
			}
		}
		if len(plan.ToolCalls) > 0 {
			emitProgress(step, "tool_calls", fmt.Sprintf("executing %d tool call(s)", len(plan.ToolCalls)), "", "")
		}
		callsExecuted := 0
		stepIntroducedNewCall := false
		for _, call := range plan.ToolCalls {
			if callsExecuted >= toolCallLimit {
				break
			}
			instanceID := strings.TrimSpace(call.InstanceID)
			toolName := strings.TrimSpace(call.ToolName)
			if instanceID == "" {
				instanceID = "selected-server"
			}
			emitProgress(step, "tool_call_start", fmt.Sprintf("running %s.%s", instanceID, toolName), instanceID, toolName)
			output, callErr := s.executeMCPToolCall(ctx, sessions, call)
			record := mcpToolExecutionRecord{
				Step:      step,
				Instance:  strings.TrimSpace(call.InstanceID),
				ToolName:  strings.TrimSpace(call.ToolName),
				Arguments: cloneMCPArguments(call.Arguments),
				Output:    truncateMCPToolOutput(output, tuiMCPChatToolOutputLimit),
			}
			if callErr != nil {
				record.Error = callErr.Error()
				emitProgress(step, "tool_call_error", fmt.Sprintf("%s.%s failed (%s)", instanceID, toolName, callErr.Error()), instanceID, toolName)
			} else {
				emitProgress(step, "tool_call_done", fmt.Sprintf("completed %s.%s", instanceID, toolName), instanceID, toolName)
			}
			signature := plannerToolCallSignature(call)
			if _, exists := seenCallSignatures[signature]; !exists {
				seenCallSignatures[signature] = struct{}{}
				stepIntroducedNewCall = true
			}
			history = append(history, record)
			callsExecuted++
		}
		if callsExecuted == 0 {
			fallback := strings.TrimSpace(plan.Response)
			if fallback != "" {
				if plannerFinalResponseNeedsRetry(fallback) {
					emitProgress(step, "retry", "placeholder response rejected; retrying", "", "")
					plannerFeedback = "Your previous response was rejected because it was a placeholder/progress note. Return the complete final answer now."
					continue
				}
				emitProgress(step, "final", "drafting final answer", "", "")
				return s.resolvePlannerFinalAnswer(
					ctx,
					req,
					catalog,
					history,
					conversation,
					"planner returned response without tool calls",
					fallback,
				)
			}
			emitProgress(step, "retry", "planner returned no tool calls; retrying", "", "")
			plannerFeedback = "No tool calls or final answer were returned. Either call tools now or return the complete final answer."
			noProgressSteps++
			if noProgressSteps >= noProgressLimit {
				break
			}
			continue
		}
		if stepIntroducedNewCall {
			noProgressSteps = 0
		} else {
			noProgressSteps++
		}
		if noProgressSteps >= noProgressLimit {
			emitProgress(step, "finalize", "repeated tool loop detected; drafting final answer", "", "")
			break
		}
		// Extend the planner budget when the model is still making novel progress near the edge.
		if step == stepBudget && stepIntroducedNewCall && stepBudget < hardStepCap {
			stepBudget++
		}
	}
	emitProgress(stepBudget, "finalize", "Finalizing answer from collected MCP tool output", "", "")
	final, err := s.synthesizeMCPToolLoopFinal(ctx, req, catalog, history, conversation, "planner exhausted iterative tool loop")
	if err != nil {
		return "", fmt.Errorf("planner exceeded %d steps without final response: %w", stepBudget, err)
	}
	return final, nil
}

// resolvePlannerFinalAnswer returns the planner final directly or synthesizes a streamed answer when requested.
func (s *tuiService) resolvePlannerFinalAnswer(
	ctx context.Context,
	req tui.MCPChatRequest,
	catalog []mcpToolCatalogEntry,
	history []mcpToolExecutionRecord,
	conversation string,
	reason string,
	final string,
) (string, error) {
	final = strings.TrimSpace(final)
	if final == "" {
		return "", fmt.Errorf("planner final response is empty")
	}
	if req.Stream == nil {
		return final, nil
	}
	synthesized, err := s.synthesizeMCPToolLoopFinal(ctx, req, catalog, history, conversation, reason)
	if err != nil {
		s.logWarn("tui mcp planner final synthesis fallback failed; returning planner final", "err", err)
		return final, nil
	}
	return synthesized, nil
}

// tryHandleDeterministicMCPIntent bypasses the planner for stable, single-purpose intents.
func (s *tuiService) tryHandleDeterministicMCPIntent(
	ctx context.Context,
	req tui.MCPChatRequest,
	instanceIDs []string,
	sessions map[string]*mcpToolSession,
	history *[]mcpToolExecutionRecord,
	progressStep *int,
) (string, bool, error) {
	if !queryRequestsRepoListOnly(req.Query) {
		return "", false, nil
	}
	emit := func(stage string, detail string, instanceID string, toolName string) {
		if progressStep == nil {
			return
		}
		*progressStep = *progressStep + 1
		emitMCPChatProgress(req, tui.MCPChatProgress{
			Step:       *progressStep,
			StepMax:    *progressStep,
			Stage:      stage,
			InstanceID: instanceID,
			ToolName:   toolName,
			Detail:     fmt.Sprintf("Step %d: %s", *progressStep, strings.TrimSpace(detail)),
		})
	}
	allRows := make([]mcpRepoListRow, 0)
	foundRepoListTool := false
	for _, instanceID := range instanceIDs {
		session := sessions[instanceID]
		if session == nil {
			continue
		}
		if _, ok := session.Tools["hylla.repo.list"]; !ok {
			continue
		}
		foundRepoListTool = true
		graphRefs := []string{""}
		if instance := s.findMCPInstance(instanceID); instance != nil {
			defaultGraph := ""
			if s != nil && s.runner != nil {
				defaultGraph = s.runner.config.MCP.DefaultGraph
			}
			graphRefs = normalizedGraphRefs(instance.Options.GraphRefs, defaultGraph)
			if len(graphRefs) == 0 {
				graphRefs = []string{""}
			}
		}
		for _, graphRef := range graphRefs {
			graphLabel := strings.TrimSpace(graphRef)
			if graphLabel == "" {
				graphLabel = "<default>"
			}
			args := map[string]any{
				"limit": 200,
			}
			if strings.TrimSpace(graphRef) != "" {
				args["graph_ref"] = strings.TrimSpace(graphRef)
			}
			emit("tool_call_start", fmt.Sprintf("running %s.hylla.repo.list (graph=%s)", instanceID, graphLabel), instanceID, "hylla.repo.list")
			result, rendered, err := s.callMCPTool(ctx, session.Client, instanceID, "hylla.repo.list", args)
			if err != nil {
				appendMCPHistoryRecord(history, mcpToolExecutionRecord{
					Step:      0,
					Instance:  instanceID,
					ToolName:  "hylla.repo.list",
					Arguments: cloneMCPArguments(args),
					Error:     err.Error(),
				})
				emit("tool_call_error", fmt.Sprintf("%s.hylla.repo.list failed (%s)", instanceID, err.Error()), instanceID, "hylla.repo.list")
				return "", true, err
			}
			record := mcpToolExecutionRecord{
				Step:      0,
				Instance:  instanceID,
				ToolName:  "hylla.repo.list",
				Arguments: cloneMCPArguments(args),
				Output:    truncateMCPToolOutput(rendered, tuiMCPChatToolOutputLimit),
			}
			if result != nil && result.IsError {
				record.Error = rendered
				appendMCPHistoryRecord(history, record)
				emit("tool_call_error", fmt.Sprintf("%s.hylla.repo.list failed (%s)", instanceID, rendered), instanceID, "hylla.repo.list")
				return "", true, fmt.Errorf("tool hylla.repo.list on %s returned an error", instanceID)
			}
			appendMCPHistoryRecord(history, record)
			emit("tool_call_done", fmt.Sprintf("completed %s.hylla.repo.list (graph=%s)", instanceID, graphLabel), instanceID, "hylla.repo.list")
			allRows = append(allRows, decodeRepoListRowsFromToolResult(result, graphRef, instanceID)...)
		}
	}
	if !foundRepoListTool {
		return "", false, nil
	}
	emit("final", "drafting final answer", "", "")
	return renderRepoListResponse(allRows), true, nil
}

// appendMCPHistoryRecord appends one tool execution record when history storage is available.
func appendMCPHistoryRecord(history *[]mcpToolExecutionRecord, record mcpToolExecutionRecord) {
	if history == nil {
		return
	}
	*history = append(*history, record)
}

// loadMCPToolHistory returns a safe copy of persisted MCP tool history for one chat session.
func (s *tuiService) loadMCPToolHistory(sessionID string) []mcpToolExecutionRecord {
	if s == nil {
		return nil
	}
	sessionID = strings.TrimSpace(sessionID)
	if sessionID == "" {
		return nil
	}
	s.mcpToolHistoryMu.Lock()
	defer s.mcpToolHistoryMu.Unlock()
	history := s.mcpToolHistoryBySession[sessionID]
	return cloneMCPToolHistory(history)
}

// saveMCPToolHistory persists bounded MCP tool history for one chat session.
func (s *tuiService) saveMCPToolHistory(sessionID string, history []mcpToolExecutionRecord) {
	if s == nil {
		return
	}
	sessionID = strings.TrimSpace(sessionID)
	if sessionID == "" {
		return
	}
	persisted := cloneMCPToolHistory(history)
	if len(persisted) > tuiMCPChatSessionHistoryLimit {
		persisted = append([]mcpToolExecutionRecord{}, persisted[len(persisted)-tuiMCPChatSessionHistoryLimit:]...)
	}
	s.mcpToolHistoryMu.Lock()
	defer s.mcpToolHistoryMu.Unlock()
	if s.mcpToolHistoryBySession == nil {
		s.mcpToolHistoryBySession = map[string][]mcpToolExecutionRecord{}
	}
	s.mcpToolHistoryBySession[sessionID] = persisted
	if len(s.mcpToolHistoryBySession) <= tuiMCPChatSessionHistoryMapLimit {
		return
	}
	for key := range s.mcpToolHistoryBySession {
		if key == sessionID {
			continue
		}
		delete(s.mcpToolHistoryBySession, key)
		break
	}
}

// cloneMCPToolHistory deep-copies tool history for safe reuse across goroutines.
func cloneMCPToolHistory(history []mcpToolExecutionRecord) []mcpToolExecutionRecord {
	if len(history) == 0 {
		return nil
	}
	out := make([]mcpToolExecutionRecord, 0, len(history))
	for _, record := range history {
		out = append(out, mcpToolExecutionRecord{
			Step:      record.Step,
			Instance:  strings.TrimSpace(record.Instance),
			ToolName:  strings.TrimSpace(record.ToolName),
			Arguments: cloneMCPArguments(record.Arguments),
			Output:    record.Output,
			Error:     record.Error,
		})
	}
	return out
}

// queryRequestsRepoListOnly reports whether the user asked for a plain repo listing.
func queryRequestsRepoListOnly(query string) bool {
	normalized := strings.ToLower(strings.Join(strings.Fields(strings.TrimSpace(query)), " "))
	if normalized == "" {
		return false
	}
	hasRepo := strings.Contains(normalized, " repo") ||
		strings.Contains(normalized, "repos") ||
		strings.Contains(normalized, "repository") ||
		strings.Contains(normalized, "repositories")
	if !hasRepo {
		return false
	}
	hasListIntent := strings.Contains(normalized, "list") ||
		strings.Contains(normalized, "show") ||
		strings.Contains(normalized, "which repo") ||
		strings.Contains(normalized, "what repo")
	if !hasListIntent {
		return false
	}
	if strings.Contains(normalized, "tool") {
		return false
	}
	complexityHints := []string{
		" and ",
		" then ",
		"what do",
		"why",
		"explain",
		"summar",
	}
	for _, hint := range complexityHints {
		if strings.Contains(normalized, hint) {
			return false
		}
	}
	return true
}

// decodeRepoListRowsFromToolResult extracts repo rows from hylla.repo.list tool output.
func decodeRepoListRowsFromToolResult(result *mcp.CallToolResult, fallbackGraphRef string, instanceID string) []mcpRepoListRow {
	type repoRow struct {
		RepoRef string `json:"repo_ref"`
		Source  string `json:"source"`
	}
	type payload struct {
		GraphRef string    `json:"graph_ref"`
		Repos    []repoRow `json:"repos"`
	}
	decode := func(raw []byte) []mcpRepoListRow {
		var parsed payload
		if len(raw) == 0 {
			return nil
		}
		if err := json.Unmarshal(raw, &parsed); err != nil {
			return nil
		}
		graphRef := strings.TrimSpace(parsed.GraphRef)
		if graphRef == "" {
			graphRef = strings.TrimSpace(fallbackGraphRef)
		}
		rows := make([]mcpRepoListRow, 0, len(parsed.Repos))
		for _, repo := range parsed.Repos {
			repoRef := strings.TrimSpace(repo.RepoRef)
			if repoRef == "" {
				continue
			}
			rows = append(rows, mcpRepoListRow{
				InstanceID: instanceID,
				GraphRef:   graphRef,
				RepoRef:    repoRef,
				Source:     strings.TrimSpace(repo.Source),
			})
		}
		return rows
	}
	if result == nil {
		return nil
	}
	rows := make([]mcpRepoListRow, 0)
	for _, content := range result.Content {
		text := strings.TrimSpace(mcp.GetTextFromContent(content))
		if text == "" {
			continue
		}
		rows = append(rows, decode([]byte(text))...)
	}
	if len(rows) > 0 {
		return rows
	}
	if result.StructuredContent == nil {
		return nil
	}
	raw, err := json.Marshal(result.StructuredContent)
	if err != nil {
		return nil
	}
	return decode(raw)
}

// renderRepoListResponse formats a deterministic user-facing repo listing.
func renderRepoListResponse(rows []mcpRepoListRow) string {
	if len(rows) == 0 {
		return "No repos found in the selected graph(s)."
	}
	type key struct {
		GraphRef string
		RepoRef  string
	}
	unique := make([]mcpRepoListRow, 0, len(rows))
	seen := map[key]struct{}{}
	instanceSet := map[string]struct{}{}
	for _, row := range rows {
		repoRef := strings.TrimSpace(row.RepoRef)
		if repoRef == "" {
			continue
		}
		graphRef := strings.TrimSpace(row.GraphRef)
		k := key{GraphRef: graphRef, RepoRef: repoRef}
		if _, exists := seen[k]; exists {
			continue
		}
		seen[k] = struct{}{}
		row.RepoRef = repoRef
		row.GraphRef = graphRef
		unique = append(unique, row)
		instanceSet[row.InstanceID] = struct{}{}
	}
	if len(unique) == 0 {
		return "No repos found in the selected graph(s)."
	}
	sort.Slice(unique, func(i, j int) bool {
		if unique[i].GraphRef != unique[j].GraphRef {
			return unique[i].GraphRef < unique[j].GraphRef
		}
		return unique[i].RepoRef < unique[j].RepoRef
	})
	lines := []string{"Repos in selected graph(s):"}
	showInstance := len(instanceSet) > 1
	for _, row := range unique {
		graphLabel := strings.TrimSpace(row.GraphRef)
		if graphLabel == "" {
			graphLabel = "<default>"
		}
		if showInstance {
			lines = append(lines, fmt.Sprintf("- [%s/%s] %s", row.InstanceID, graphLabel, row.RepoRef))
			continue
		}
		lines = append(lines, fmt.Sprintf("- [%s] %s", graphLabel, row.RepoRef))
	}
	lines = append(lines, fmt.Sprintf("Total repos: %d", len(unique)))
	return strings.Join(lines, "\n")
}

// mcpPlannerStepBudget returns an algorithmic planner budget for this graph-chat turn.
func (s *tuiService) mcpPlannerStepBudget(toolCount int, query string, conversation string, historyLen int) int {
	maxConfigured := core.DefaultChatPlannerMaxSteps
	if s != nil && s.runner != nil && s.runner.config.Chat.PlannerMaxSteps > 0 {
		maxConfigured = s.runner.config.Chat.PlannerMaxSteps
	}
	if maxConfigured <= 0 {
		maxConfigured = core.DefaultChatPlannerMaxSteps
	}
	minBudget := 3
	if toolCount > 0 {
		// Scale budget by available tool breadth so larger catalogs can still plan effectively.
		minBudget += (toolCount + 5) / 6
	}
	complexityBonus := mcpPlannerComplexityBonus(query, conversation, historyLen)
	budget := minBudget + complexityBonus
	if budget > maxConfigured {
		budget = maxConfigured
	}
	if budget < 1 {
		budget = 1
	}
	return budget
}

// mcpPlannerHardStepCap returns an absolute planner loop ceiling.
func (s *tuiService) mcpPlannerHardStepCap(base int) int {
	if base <= 0 {
		base = core.DefaultChatPlannerMaxSteps
	}
	cap := base + tuiMCPChatPlannerStepBonusCap
	if cap < base {
		cap = base
	}
	if cap > tuiMCPChatPlannerAbsoluteStepCap {
		cap = tuiMCPChatPlannerAbsoluteStepCap
	}
	if cap <= 0 {
		return tuiMCPChatPlannerAbsoluteStepCap
	}
	return cap
}

// mcpPlannerComplexityBonus estimates additional planning budget from query and turn complexity.
func mcpPlannerComplexityBonus(query string, conversation string, historyLen int) int {
	normalizedQuery := strings.ToLower(strings.Join(strings.Fields(strings.TrimSpace(query)), " "))
	normalizedConversation := strings.ToLower(strings.Join(strings.Fields(strings.TrimSpace(conversation)), " "))
	text := normalizedQuery
	if text == "" {
		text = normalizedConversation
	}
	bonus := 0
	cues := []string{
		" and ",
		" then ",
		" also ",
		" compare ",
		" summarize ",
		" explain ",
		" why ",
		" how ",
		" each ",
		" every ",
	}
	for _, cue := range cues {
		if strings.Contains(text, cue) {
			bonus++
		}
		if bonus >= 4 {
			break
		}
	}
	if strings.Count(text, "?") > 1 {
		bonus++
	}
	if historyLen >= 12 {
		bonus++
	}
	if historyLen >= 36 {
		bonus++
	}
	if bonus > 6 {
		bonus = 6
	}
	if bonus < 0 {
		return 0
	}
	return bonus
}

// plannerStepBudgetFromHint applies an optional planner-provided budget hint with safety bounds.
func plannerStepBudgetFromHint(current int, hardCap int, currentStep int, hint *int) int {
	if hint == nil {
		return current
	}
	next := *hint
	if next < currentStep {
		next = currentStep
	}
	if next < 1 {
		next = 1
	}
	if hardCap > 0 && next > hardCap {
		next = hardCap
	}
	return next
}

// mcpPlannerToolCallLimit returns the per-step tool call cap for planner execution.
func (s *tuiService) mcpPlannerToolCallLimit() int {
	limit := core.DefaultChatPlannerMaxToolCalls
	if s != nil && s.runner != nil && s.runner.config.Chat.PlannerMaxToolCalls > 0 {
		limit = s.runner.config.Chat.PlannerMaxToolCalls
	}
	if limit <= 0 {
		limit = core.DefaultChatPlannerMaxToolCalls
	}
	return limit
}

// mcpPlannerNoProgressLimit returns the number of repeated no-progress steps allowed before synthesis.
func (s *tuiService) mcpPlannerNoProgressLimit() int {
	limit := core.DefaultChatPlannerNoProgressLimit
	if s != nil && s.runner != nil && s.runner.config.Chat.PlannerNoProgressLimit > 0 {
		limit = s.runner.config.Chat.PlannerNoProgressLimit
	}
	if limit <= 0 {
		limit = core.DefaultChatPlannerNoProgressLimit
	}
	return limit
}

// synthesizeMCPToolLoopFinal requests a single final answer from accumulated tool outputs.
func (s *tuiService) synthesizeMCPToolLoopFinal(
	ctx context.Context,
	req tui.MCPChatRequest,
	catalog []mcpToolCatalogEntry,
	history []mcpToolExecutionRecord,
	conversation string,
	reason string,
) (string, error) {
	maxTokens := req.MaxTokens
	if maxTokens <= 0 {
		maxTokens = tuiMCPChatPlannerDefaultOutputTokens
	}
	prompt := buildMCPFinalSynthesisPrompt(catalog, history, conversation, reason)
	allowStreaming := req.Stream != nil
	response, err := s.runPlannerCompletion(ctx, req, prompt, maxTokens, nil, allowStreaming)
	if err != nil {
		return "", err
	}
	final := extractPlannerFinalText(response)
	if allowStreaming {
		final = strings.TrimSpace(final)
		if final == "" {
			return "", fmt.Errorf("final synthesis response is empty")
		}
		if plannerFinalResponseNeedsRetry(final) {
			return "", fmt.Errorf("final synthesis returned placeholder response")
		}
		return final, nil
	}
	if plannerFinalResponseNeedsRetry(final) || strings.TrimSpace(final) == "" {
		retryPrompt := strings.Join([]string{
			prompt,
			"",
			"IMPORTANT:",
			"- Return the complete final answer now.",
			"- Do not output a planning note or placeholder text.",
			"- Do not ask for additional confirmation.",
		}, "\n")
		retryText, retryErr := s.runPlannerCompletion(ctx, req, retryPrompt, maxTokens, nil, false)
		if retryErr != nil {
			return "", fmt.Errorf("final synthesis retry failed: %w", retryErr)
		}
		final = extractPlannerFinalText(retryText)
	}
	final = strings.TrimSpace(final)
	if final == "" {
		return "", fmt.Errorf("final synthesis response is empty")
	}
	if plannerFinalResponseNeedsRetry(final) {
		return "", fmt.Errorf("final synthesis returned placeholder response")
	}
	return final, nil
}

// extractPlannerFinalText normalizes completion text and unwraps structured planner JSON when present.
func extractPlannerFinalText(raw string) string {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return ""
	}
	plan, err := decodeMCPToolPlannerResponse(raw)
	if err != nil {
		return raw
	}
	if strings.EqualFold(plan.Action, "final") && strings.TrimSpace(plan.Response) != "" {
		return strings.TrimSpace(plan.Response)
	}
	return raw
}

// plannerToolCallSignature returns a stable signature for repeated tool-loop detection.
func plannerToolCallSignature(call mcpToolCallPlan) string {
	clone := mcpToolCallPlan{
		InstanceID: strings.TrimSpace(call.InstanceID),
		ToolName:   strings.TrimSpace(call.ToolName),
		Arguments:  cloneMCPArguments(call.Arguments),
	}
	raw, err := json.Marshal(clone)
	if err != nil {
		return fmt.Sprintf("%s|%s", clone.InstanceID, clone.ToolName)
	}
	return string(raw)
}

// emitMCPChatProgress reports graph-chat planner/tool progress when a callback is configured.
func emitMCPChatProgress(req tui.MCPChatRequest, progress tui.MCPChatProgress) {
	if req.Progress == nil {
		return
	}
	defer func() {
		_ = recover()
	}()
	req.Progress(progress)
}

// runPlannerCompletion requests one planner response and retries in plain text mode when schema mode fails.
func (s *tuiService) runPlannerCompletion(
	ctx context.Context,
	req tui.MCPChatRequest,
	plannerPrompt string,
	maxTokens int,
	schema *core.StructuredOutputSchema,
	allowStream bool,
) (string, error) {
	chatReq := tui.ChatRequest{
		ProviderRef: req.ProviderRef,
		Model:       req.Model,
		Prompt:      plannerPrompt,
		MaxTokens:   maxTokens,
		Temperature: 0.0,
		Timeout:     req.Timeout,
		Schema:      schema,
	}
	if allowStream && schema == nil && req.Stream != nil {
		chatReq.Stream = req.Stream
	}
	planText, err := tuiChatCompletion(s, ctx, chatReq)
	if err == nil {
		return planText, nil
	}
	if schema == nil {
		retryPrompt := strings.Join([]string{
			plannerPrompt,
			"",
			"IMPORTANT:",
			"- Return a non-empty response now.",
			"- Do not return placeholder text.",
		}, "\n")
		chatReq.Prompt = retryPrompt
		plainText, retryErr := tuiChatCompletion(s, ctx, chatReq)
		if retryErr != nil {
			return "", fmt.Errorf("planner completion failed (initial: %v; retry: %w)", err, retryErr)
		}
		return plainText, nil
	}
	s.logWarn("tui mcp planner structured completion failed; retrying plain-text completion", "err", err)
	chatReq.Schema = nil
	plainText, retryErr := tuiChatCompletion(s, ctx, chatReq)
	if retryErr != nil {
		forcePrompt := strings.Join([]string{
			plannerPrompt,
			"",
			"IMPORTANT:",
			"- Return a non-empty plain-text response now.",
			"- Do not return placeholder text.",
		}, "\n")
		chatReq.Prompt = forcePrompt
		forcedText, forcedErr := tuiChatCompletion(s, ctx, chatReq)
		if forcedErr != nil {
			return "", fmt.Errorf("planner completion failed (structured: %v; fallback: %v; forced: %w)", err, retryErr, forcedErr)
		}
		return forcedText, nil
	}
	return plainText, nil
}

// mcpToolPlannerSchema defines the structured planner payload for MCP graph chat.
func mcpToolPlannerSchema() core.StructuredOutputSchema {
	return core.StructuredOutputSchema{
		Name:        "hylla_mcp_tool_plan_v1",
		Description: "Planner response for MCP graph chat with either tool calls or a final answer.",
		Properties: map[string]any{
			"action": map[string]any{
				"type":        "string",
				"enum":        []string{"tool_calls", "final"},
				"description": "Planner action for this step.",
			},
			"response": map[string]any{
				"type":        "string",
				"description": "Complete user-facing final answer text for this turn.",
			},
			"step_budget_hint": map[string]any{
				"type":        "integer",
				"minimum":     1,
				"maximum":     tuiMCPChatPlannerAbsoluteStepCap,
				"description": "Optional total planner-step estimate for this turn.",
			},
			"tool_calls": map[string]any{
				"type": "array",
				"items": map[string]any{
					"type": "object",
					"properties": map[string]any{
						"instance_id": map[string]any{
							"type":        "string",
							"description": "Target MCP instance ID from the available tool catalog.",
						},
						"tool_name": map[string]any{
							"type":        "string",
							"description": "Exact MCP tool name to execute.",
						},
						"arguments": map[string]any{
							"type":                 "object",
							"additionalProperties": true,
							"description":          "Tool arguments payload.",
						},
					},
					"required":             []string{"instance_id", "tool_name", "arguments"},
					"additionalProperties": false,
				},
			},
		},
		Required: []string{"action", "response", "tool_calls"},
		Strict:   true,
	}
}

// openMCPToolSessions connects to selected servers and discovers available MCP tools.
func (s *tuiService) openMCPToolSessions(ctx context.Context, instanceIDs []string) (map[string]*mcpToolSession, error) {
	sessions := make(map[string]*mcpToolSession, len(instanceIDs))
	for _, instanceID := range instanceIDs {
		instance := s.findMCPInstance(instanceID)
		if instance == nil || instance.isStopped() {
			closeMCPToolSessions(sessions)
			return nil, fmt.Errorf("selected MCP server %q is not running", instanceID)
		}
		baseURL := mcpBaseURL(instance.ListenAddr, instance.Endpoint)
		client, err := newMCPToolClient(baseURL)
		if err != nil {
			closeMCPToolSessions(sessions)
			return nil, fmt.Errorf("connect to MCP server %q at %s: %w", instanceID, baseURL, err)
		}
		if err := initializeMCPClient(ctx, client); err != nil {
			_ = client.Close()
			closeMCPToolSessions(sessions)
			return nil, fmt.Errorf("initialize MCP server %q: %w", instanceID, err)
		}
		toolResult, err := client.ListTools(ctx, mcp.ListToolsRequest{})
		if err != nil {
			_ = client.Close()
			closeMCPToolSessions(sessions)
			return nil, fmt.Errorf("list MCP tools for %q: %w", instanceID, err)
		}
		tools := map[string]mcp.Tool{}
		for _, tool := range toolResult.Tools {
			name := strings.TrimSpace(tool.Name)
			if name == "" {
				continue
			}
			tools[name] = tool
		}
		s.logDebug("tui mcp chat tools discovered", "instance_id", instanceID, "tool_count", len(tools))
		sessions[instanceID] = &mcpToolSession{
			InstanceID: instanceID,
			ListenAddr: instance.ListenAddr,
			Endpoint:   instance.Endpoint,
			Client:     client,
			Tools:      tools,
		}
	}
	return sessions, nil
}

// closeMCPToolSessions releases all open MCP transport clients.
func closeMCPToolSessions(sessions map[string]*mcpToolSession) {
	for _, session := range sessions {
		if session == nil || session.Client == nil {
			continue
		}
		_ = session.Client.Close()
	}
}

// buildMCPToolCatalog flattens discovered tools into planner-facing descriptors.
func buildMCPToolCatalog(sessions map[string]*mcpToolSession) []mcpToolCatalogEntry {
	if len(sessions) == 0 {
		return nil
	}
	catalog := make([]mcpToolCatalogEntry, 0)
	for _, session := range sessions {
		if session == nil {
			continue
		}
		for name, tool := range session.Tools {
			catalog = append(catalog, mcpToolCatalogEntry{
				InstanceID:  session.InstanceID,
				ToolName:    name,
				Description: strings.TrimSpace(tool.Description),
				InputSchema: toolInputSchema(tool),
			})
		}
	}
	sort.Slice(catalog, func(i, j int) bool {
		if catalog[i].InstanceID != catalog[j].InstanceID {
			return catalog[i].InstanceID < catalog[j].InstanceID
		}
		return catalog[i].ToolName < catalog[j].ToolName
	})
	return catalog
}

// toolInputSchema normalizes a tool argument schema into a planner-friendly map.
func toolInputSchema(tool mcp.Tool) map[string]any {
	if len(tool.RawInputSchema) > 0 {
		var raw map[string]any
		if err := json.Unmarshal(tool.RawInputSchema, &raw); err == nil {
			return raw
		}
	}
	raw, err := json.Marshal(tool.InputSchema)
	if err != nil {
		return nil
	}
	var out map[string]any
	if err := json.Unmarshal(raw, &out); err != nil {
		return nil
	}
	return out
}

// buildMCPPlannerPrompt renders planner instructions with live tool catalog and execution history.
func buildMCPPlannerPrompt(
	catalog []mcpToolCatalogEntry,
	history []mcpToolExecutionRecord,
	conversation string,
	feedback string,
) string {
	catalogJSON := marshalPlannerJSON(catalog)
	historyJSON := marshalPlannerJSON(history)
	historyJSON = truncateMCPToolOutput(historyJSON, tuiMCPChatToolHistoryLimit)
	feedback = strings.TrimSpace(feedback)
	return strings.Join([]string{
		"You are Hylla's MCP tool orchestrator.",
		"Goal: fully answer the user's latest request in this turn.",
		"Write final answers in natural language and start with the direct answer.",
		"If the request has multiple parts, satisfy every part before returning action=\"final\".",
		"Never invent tool results; only use results present in tool_execution_history.",
		"tool_execution_history may include evidence from earlier turns in this same chat session.",
		"When the user asks follow-up questions, reuse prior tool evidence from tool_execution_history directly.",
		"If required evidence is missing, call tools directly; do not ask the user for permission.",
		"If the user asks what tools are available, answer directly from available_tools.",
		"If the user asks what graphs are configured, call hylla.graph.list unless tool_execution_history already has current graph.list output.",
		"If the user asks to list repos in the graph/DB, call hylla.repo.list (not hylla.search with wildcard queries).",
		"If the user asks what those repos do, call hylla.repo.overview for each repo_ref returned by hylla.repo.list.",
		"Do not ask the user for repo_ref when hylla.repo.list can discover repos.",
		"When the user asks what repos/codebases do, answer with short purpose statements, not raw metadata dumps.",
		"When the user does not ask for raw metadata, summarize meaning instead of dumping timestamps/IDs/config fields.",
		"Do not repeat the same tool call with identical arguments if it already ran in tool_execution_history.",
		"If enough evidence exists to answer, return action=\"final\" immediately.",
		"Avoid exploratory loops: call only the minimum tools needed to answer this turn.",
		"Do not claim that tool history is unavailable when tool_execution_history is non-empty.",
		"Do not return placeholder/progress text such as \"I'll return...\", \"Returning...\", or \"Preparing to...\".",
		"Do not return self-instructions like \"Use existing ... to produce a final answer\".",
		"When action is \"final\", response must be the complete answer for the user in this turn.",
		"Provide step_budget_hint as your total planner-step estimate (1-40) for this turn.",
		"When finalizing now, set step_budget_hint to the current step number.",
		"Return ONLY valid JSON in this exact shape:",
		`{"action":"tool_calls|final","response":"string","tool_calls":[{"instance_id":"string","tool_name":"string","arguments":{}}],"step_budget_hint":1}`,
		"When action is \"final\", tool_calls must be empty.",
		"When action is \"tool_calls\", response must be empty.",
		"",
		"planner_feedback:",
		ifEmpty(feedback, "(none)"),
		"",
		"available_tools:",
		catalogJSON,
		"",
		"tool_execution_history:",
		historyJSON,
		"",
		"user_conversation:",
		strings.TrimSpace(conversation),
	}, "\n")
}

// buildMCPFinalSynthesisPrompt renders a non-tool final-answer prompt from accumulated MCP outputs.
func buildMCPFinalSynthesisPrompt(
	catalog []mcpToolCatalogEntry,
	history []mcpToolExecutionRecord,
	conversation string,
	reason string,
) string {
	catalogJSON := marshalPlannerJSON(catalog)
	historyJSON := marshalPlannerJSON(history)
	historyJSON = truncateMCPToolOutput(historyJSON, tuiMCPChatFinalSynthesisHistoryLimit)
	reason = strings.TrimSpace(reason)
	return strings.Join([]string{
		"You are Hylla's MCP graph assistant.",
		"Tool execution has finished for this turn.",
		"tool_execution_history may include evidence from earlier turns in this same chat session.",
		"Return the final user-facing answer now using ONLY tool_execution_history evidence.",
		"Answer the user's latest request directly and naturally.",
		"Start with the answer, then include brief supporting evidence.",
		"If the user asked for a simple list, return only that list and stop.",
		"Do not dump raw metadata unless the user explicitly asked for raw fields/JSON.",
		"Do NOT request additional MCP tool calls.",
		"Do NOT output planning notes, placeholders, or confirmation requests.",
		"If a tool failed or evidence is incomplete, state that briefly and continue with the best grounded answer.",
		"",
		"synthesis_reason:",
		ifEmpty(reason, "(none)"),
		"",
		"available_tools:",
		catalogJSON,
		"",
		"tool_execution_history:",
		historyJSON,
		"",
		"user_conversation:",
		strings.TrimSpace(conversation),
	}, "\n")
}

// plannerFinalResponseNeedsRetry returns true when a planner "final" response is a meta placeholder.
func plannerFinalResponseNeedsRetry(response string) bool {
	text := strings.ToLower(strings.Join(strings.Fields(strings.TrimSpace(response)), " "))
	if text == "" {
		return true
	}
	internalMarkers := []string{
		"tool_execution_history",
		"available_tools",
		`action="final"`,
		"tool_calls",
	}
	for _, marker := range internalMarkers {
		if strings.Contains(text, marker) {
			return true
		}
	}
	placeholderPrefixes := []string{
		"plan:",
		"i will answer",
		"i'll answer",
		"i will use",
		"i'll use",
		"i'll return",
		"i will return",
		"returning ",
		"preparing to ",
		"calling tools",
		"running tools",
		"use existing ",
		"using existing ",
		"use existing tool outputs",
		"using existing tool outputs",
		"using tool outputs",
		"i can do that now",
		"i can do that",
		"i can run that",
		"please provide",
		"please confirm",
		"i can do that -",
	}
	for _, prefix := range placeholderPrefixes {
		if strings.HasPrefix(text, prefix) {
			return true
		}
	}
	placeholderFragments := []string{
		"do not run additional mcp tools",
		"i only have the keyword-search results",
		"need your confirmation",
		"to produce a final answer",
		"no additional tool calls are needed",
		"no further mcp tool calls needed",
		"use existing hylla.graph.list output",
		"use existing hylla.repo.list output",
		"no further tool calls needed",
	}
	for _, fragment := range placeholderFragments {
		if strings.Contains(text, fragment) {
			return true
		}
	}
	return false
}

// ifEmpty returns fallback when value is empty after trimming space.
func ifEmpty(value string, fallback string) string {
	if strings.TrimSpace(value) == "" {
		return fallback
	}
	return value
}

// marshalPlannerJSON serializes planner context to indented JSON with a safe fallback.
func marshalPlannerJSON(value any) string {
	raw, err := json.MarshalIndent(value, "", "  ")
	if err != nil {
		return "[]"
	}
	return string(raw)
}

// decodeMCPToolPlannerResponse parses planner JSON into a normalized action payload.
func decodeMCPToolPlannerResponse(raw string) (mcpToolPlannerResponse, error) {
	text := strings.TrimSpace(raw)
	if text == "" {
		return mcpToolPlannerResponse{}, fmt.Errorf("planner response is empty")
	}
	candidates := plannerJSONCandidates(text)
	if len(candidates) == 0 {
		if strings.HasPrefix(text, "{") || strings.HasPrefix(text, "[") {
			return mcpToolPlannerResponse{}, fmt.Errorf("planner response JSON is invalid")
		}
		return normalizePlannerResponse(mcpToolPlannerResponse{
			Action:   "final",
			Response: text,
		})
	}
	var decoded []mcpToolPlannerResponse
	for _, candidate := range candidates {
		var plan mcpToolPlannerResponse
		if err := json.Unmarshal([]byte(candidate), &plan); err != nil {
			continue
		}
		normalized, err := normalizePlannerResponse(plan)
		if err != nil {
			continue
		}
		decoded = append(decoded, normalized)
	}
	if len(decoded) == 0 {
		return mcpToolPlannerResponse{}, fmt.Errorf("planner response JSON did not match expected shape")
	}
	return decoded[len(decoded)-1], nil
}

// plannerJSONCandidates extracts valid top-level JSON object candidates from model output.
func plannerJSONCandidates(text string) []string {
	text = strings.TrimSpace(text)
	if text == "" {
		return nil
	}
	candidates := make([]string, 0, 4)
	if json.Valid([]byte(text)) {
		candidates = append(candidates, text)
	}
	candidates = append(candidates, extractPlannerJSONObjectCandidates(text)...)
	if len(candidates) == 0 {
		return nil
	}
	unique := make([]string, 0, len(candidates))
	seen := map[string]struct{}{}
	for _, candidate := range candidates {
		candidate = strings.TrimSpace(candidate)
		if candidate == "" {
			continue
		}
		if _, ok := seen[candidate]; ok {
			continue
		}
		seen[candidate] = struct{}{}
		unique = append(unique, candidate)
	}
	return unique
}

// extractPlannerJSONObjectCandidates returns balanced JSON object slices found in text.
func extractPlannerJSONObjectCandidates(text string) []string {
	text = strings.TrimSpace(text)
	if text == "" {
		return nil
	}
	candidates := make([]string, 0, 4)
	start := -1
	depth := 0
	inString := false
	escaped := false
	for idx, r := range text {
		if inString {
			if escaped {
				escaped = false
				continue
			}
			if r == '\\' {
				escaped = true
				continue
			}
			if r == '"' {
				inString = false
			}
			continue
		}
		switch r {
		case '"':
			inString = true
		case '{':
			if depth == 0 {
				start = idx
			}
			depth++
		case '}':
			if depth == 0 {
				continue
			}
			depth--
			if depth == 0 && start >= 0 {
				candidate := strings.TrimSpace(text[start : idx+1])
				if candidate != "" && json.Valid([]byte(candidate)) {
					candidates = append(candidates, candidate)
				}
				start = -1
			}
		}
	}
	return candidates
}

// normalizePlannerResponse trims and validates planner response fields.
func normalizePlannerResponse(plan mcpToolPlannerResponse) (mcpToolPlannerResponse, error) {
	plan.Action = strings.ToLower(strings.TrimSpace(plan.Action))
	plan.Response = strings.TrimSpace(plan.Response)
	for idx := range plan.ToolCalls {
		plan.ToolCalls[idx].InstanceID = strings.TrimSpace(plan.ToolCalls[idx].InstanceID)
		plan.ToolCalls[idx].ToolName = strings.TrimSpace(plan.ToolCalls[idx].ToolName)
		if plan.ToolCalls[idx].Arguments == nil {
			plan.ToolCalls[idx].Arguments = map[string]any{}
		}
	}
	switch plan.Action {
	case "tool_calls":
		if len(plan.ToolCalls) == 0 && plan.Response != "" {
			plan.Action = "final"
		}
	case "final":
		if plan.Response == "" && len(plan.ToolCalls) > 0 {
			plan.Action = "tool_calls"
		}
	case "":
		if len(plan.ToolCalls) > 0 {
			plan.Action = "tool_calls"
		} else {
			plan.Action = "final"
		}
	default:
		return mcpToolPlannerResponse{}, fmt.Errorf("unknown planner action %q", plan.Action)
	}
	return plan, nil
}

// executeMCPToolCall executes a validated planner tool call against the selected MCP server.
func (s *tuiService) executeMCPToolCall(
	ctx context.Context,
	sessions map[string]*mcpToolSession,
	call mcpToolCallPlan,
) (string, error) {
	session, err := resolveToolSessionForCall(sessions, call.InstanceID)
	if err != nil {
		return "", err
	}
	toolName := strings.TrimSpace(call.ToolName)
	if toolName == "" {
		return "", fmt.Errorf("tool_name is empty")
	}
	if _, ok := session.Tools[toolName]; !ok {
		return "", fmt.Errorf("tool %q is not available on %s", toolName, session.InstanceID)
	}
	args := cloneMCPArguments(call.Arguments)
	callReq := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Name:      toolName,
			Arguments: args,
		},
	}
	result, err := session.Client.CallTool(ctx, callReq)
	if err != nil {
		return "", fmt.Errorf("tool %s on %s failed: %w", toolName, session.InstanceID, err)
	}
	rendered := flattenMCPToolResult(result)
	if result != nil && result.IsError {
		return rendered, fmt.Errorf("tool %s on %s returned an error", toolName, session.InstanceID)
	}
	return rendered, nil
}

// resolveToolSessionForCall selects the target MCP session for one planner tool call.
func resolveToolSessionForCall(sessions map[string]*mcpToolSession, instanceID string) (*mcpToolSession, error) {
	if len(sessions) == 0 {
		return nil, fmt.Errorf("no active MCP sessions")
	}
	instanceID = strings.TrimSpace(instanceID)
	if instanceID == "" {
		if len(sessions) == 1 {
			for _, session := range sessions {
				return session, nil
			}
		}
		return nil, fmt.Errorf("instance_id is required when multiple MCP servers are selected")
	}
	session, ok := sessions[instanceID]
	if !ok || session == nil {
		return nil, fmt.Errorf("mcp instance %q is not selected", instanceID)
	}
	return session, nil
}

// cloneMCPArguments copies tool arguments for safe planner/tool history use.
func cloneMCPArguments(args map[string]any) map[string]any {
	if len(args) == 0 {
		return map[string]any{}
	}
	raw, err := json.Marshal(args)
	if err != nil {
		out := make(map[string]any, len(args))
		for key, value := range args {
			out[key] = value
		}
		return out
	}
	var out map[string]any
	if err := json.Unmarshal(raw, &out); err != nil {
		out = make(map[string]any, len(args))
		for key, value := range args {
			out[key] = value
		}
		return out
	}
	if out == nil {
		return map[string]any{}
	}
	return out
}

// mcpKeywordSearchHit captures the minimal fields needed for graph-chat follow-up calls.
type mcpKeywordSearchHit struct {
	GraphRef string
	RepoRef  string
	NodeID   string
}

// collectMCPToolContext gathers keyword hits and follow-up MCP evidence per selected server.
func (s *tuiService) collectMCPToolContext(ctx context.Context, instanceIDs []string, query string) (string, error) {
	sections := make([]string, 0, len(instanceIDs))
	for _, instanceID := range instanceIDs {
		instance := s.findMCPInstance(instanceID)
		if instance == nil || instance.isStopped() {
			return "", fmt.Errorf("selected MCP server %q is not running", instanceID)
		}
		baseURL := mcpBaseURL(instance.ListenAddr, instance.Endpoint)
		client, err := newMCPToolClient(baseURL)
		if err != nil {
			return "", fmt.Errorf("connect to MCP server %q at %s: %w", instanceID, baseURL, err)
		}
		section, callErr := func() (string, error) {
			defer func() { _ = client.Close() }()
			if err := initializeMCPClient(ctx, client); err != nil {
				return "", fmt.Errorf("initialize MCP server %q: %w", instanceID, err)
			}
			graphRefs := normalizedGraphRefs(instance.Options.GraphRefs, s.runner.config.MCP.DefaultGraph)
			if len(graphRefs) == 0 {
				graphRefs = []string{""}
			}
			graphSections := make([]string, 0, len(graphRefs))
			for _, graphRef := range graphRefs {
				graphArg := strings.TrimSpace(graphRef)
				graphLabel := graphArg
				if graphLabel == "" {
					graphLabel = "<default>"
				}

				keywordArgs := map[string]any{
					"query": query,
					"limit": tuiMCPChatKeywordLimit,
				}
				if graphArg != "" {
					keywordArgs["graph_ref"] = graphArg
				}
				keywordResult, keywordRendered, err := s.callMCPTool(ctx, client, instanceID, "hylla.search.keyword", keywordArgs)
				if err != nil {
					return "", err
				}
				perGraphSections := []string{
					formatMCPToolSection("hylla.search.keyword", map[string]string{
						"graph_ref": graphLabel,
					}, keywordRendered),
				}

				targets := selectNodeFullTargets(keywordResult, graphArg, tuiMCPChatNodeFullTargets)
				collectedRepoRefs := make([]string, 0, tuiMCPChatRepoOverviewTargets)
				seenRepoRefs := map[string]struct{}{}
				for _, target := range targets {
					nodeArgs := map[string]any{
						"repo_ref": target.RepoRef,
						"node_id":  target.NodeID,
						"limit":    tuiMCPChatNodeFullLimit,
					}
					if strings.TrimSpace(target.GraphRef) != "" {
						nodeArgs["graph_ref"] = target.GraphRef
					}
					_, nodeRendered, err := s.callMCPTool(ctx, client, instanceID, "hylla.node.full", nodeArgs)
					if err != nil {
						s.logWarn(
							"tui mcp chat optional tool call failed",
							"instance_id", instanceID,
							"tool", "hylla.node.full",
							"node_id", target.NodeID,
							"err", err,
						)
						continue
					}
					perGraphSections = append(perGraphSections, formatMCPToolSection("hylla.node.full", map[string]string{
						"graph_ref": fallbackText(target.GraphRef, graphLabel),
						"repo_ref":  target.RepoRef,
						"node_id":   target.NodeID,
					}, nodeRendered))
					if _, exists := seenRepoRefs[target.RepoRef]; !exists && len(collectedRepoRefs) < tuiMCPChatRepoOverviewTargets {
						seenRepoRefs[target.RepoRef] = struct{}{}
						collectedRepoRefs = append(collectedRepoRefs, target.RepoRef)
					}
				}

				for _, repoRef := range extractRepoRefsFromKeywordResults(keywordResult, tuiMCPChatRepoOverviewTargets) {
					if len(collectedRepoRefs) >= tuiMCPChatRepoOverviewTargets {
						break
					}
					if _, exists := seenRepoRefs[repoRef]; exists {
						continue
					}
					seenRepoRefs[repoRef] = struct{}{}
					collectedRepoRefs = append(collectedRepoRefs, repoRef)
				}
				for _, repoRef := range collectedRepoRefs {
					overviewArgs := map[string]any{
						"repo_ref":        repoRef,
						"limit":           tuiMCPChatRepoOverviewLimit,
						"include_summary": true,
					}
					if graphArg != "" {
						overviewArgs["graph_ref"] = graphArg
					}
					_, overviewRendered, err := s.callMCPTool(ctx, client, instanceID, "hylla.repo.overview", overviewArgs)
					if err != nil {
						s.logWarn(
							"tui mcp chat optional tool call failed",
							"instance_id", instanceID,
							"tool", "hylla.repo.overview",
							"repo_ref", repoRef,
							"err", err,
						)
						continue
					}
					perGraphSections = append(perGraphSections, formatMCPToolSection("hylla.repo.overview", map[string]string{
						"graph_ref": graphLabel,
						"repo_ref":  repoRef,
					}, overviewRendered))
				}

				if queryAsksForCount(query) {
					dqlArgs := map[string]any{
						"query": "query { total(func: has(dgraph.type)) { total: count(uid) } }",
					}
					if graphArg != "" {
						dqlArgs["graph_ref"] = graphArg
					}
					_, dqlRendered, err := s.callMCPTool(ctx, client, instanceID, "hylla.dql.query", dqlArgs)
					if err != nil {
						s.logWarn(
							"tui mcp chat optional tool call failed",
							"instance_id", instanceID,
							"tool", "hylla.dql.query",
							"err", err,
						)
					} else {
						perGraphSections = append(perGraphSections, formatMCPToolSection("hylla.dql.query", map[string]string{
							"graph_ref": graphLabel,
						}, dqlRendered))
					}
				}

				graphSections = append(graphSections, strings.Join(perGraphSections, "\n\n"))
			}
			return fmt.Sprintf("MCP %s (%s%s)\n%s", instanceID, instance.ListenAddr, instance.Endpoint, strings.Join(graphSections, "\n\n")), nil
		}()
		if callErr != nil {
			return "", callErr
		}
		sections = append(sections, section)
	}
	if len(sections) == 0 {
		return "", fmt.Errorf("no MCP tool output collected")
	}
	return strings.Join(sections, "\n\n"), nil
}

// callMCPTool executes and flattens one MCP tool call for graph-chat prompt context.
func (s *tuiService) callMCPTool(
	ctx context.Context,
	client mcpToolClient,
	instanceID string,
	toolName string,
	args map[string]any,
) (*mcp.CallToolResult, string, error) {
	callReq := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Name:      toolName,
			Arguments: args,
		},
	}
	callResult, err := client.CallTool(ctx, callReq)
	if err != nil {
		return nil, "", fmt.Errorf("MCP tool call %s failed on %q: %w", toolName, instanceID, err)
	}
	rendered := truncateMCPToolOutput(flattenMCPToolResult(callResult), tuiMCPChatToolOutputLimit)
	s.logDebug(
		"tui mcp chat tool call completed",
		"instance_id", instanceID,
		"tool", toolName,
		"graph_ref", mcpToolArgString(args, "graph_ref"),
		"output_len", len(rendered),
	)
	return callResult, rendered, nil
}

// formatMCPToolSection renders a stable header plus body for one MCP call result.
func formatMCPToolSection(toolName string, meta map[string]string, body string) string {
	headerParts := []string{fmt.Sprintf("tool=%s", strings.TrimSpace(toolName))}
	keys := make([]string, 0, len(meta))
	for key := range meta {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	for _, key := range keys {
		value := strings.TrimSpace(meta[key])
		if value == "" {
			continue
		}
		headerParts = append(headerParts, fmt.Sprintf("%s=%s", key, value))
	}
	return strings.Join(headerParts, " ") + "\n" + strings.TrimSpace(body)
}

// truncateMCPToolOutput limits tool payload size to keep prompts responsive and readable.
func truncateMCPToolOutput(text string, maxRunes int) string {
	text = strings.TrimSpace(text)
	if maxRunes <= 0 {
		return text
	}
	runes := []rune(text)
	if len(runes) <= maxRunes {
		return text
	}
	if maxRunes <= 1 {
		return string(runes[:maxRunes])
	}
	return strings.TrimSpace(string(runes[:maxRunes-1])) + "…"
}

// selectNodeFullTargets chooses a bounded set of node.full follow-up targets.
func selectNodeFullTargets(result *mcp.CallToolResult, fallbackGraphRef string, limit int) []mcpKeywordSearchHit {
	if limit <= 0 {
		return nil
	}
	hits := decodeKeywordSearchHits(result)
	seen := map[string]struct{}{}
	targets := make([]mcpKeywordSearchHit, 0, limit)
	for _, hit := range hits {
		nodeID := strings.TrimSpace(hit.NodeID)
		repoRef := strings.TrimSpace(hit.RepoRef)
		if nodeID == "" || repoRef == "" {
			continue
		}
		graphRef := strings.TrimSpace(hit.GraphRef)
		if graphRef == "" {
			graphRef = strings.TrimSpace(fallbackGraphRef)
		}
		key := graphRef + "|" + repoRef + "|" + nodeID
		if _, exists := seen[key]; exists {
			continue
		}
		seen[key] = struct{}{}
		targets = append(targets, mcpKeywordSearchHit{
			GraphRef: graphRef,
			RepoRef:  repoRef,
			NodeID:   nodeID,
		})
		if len(targets) >= limit {
			break
		}
	}
	return targets
}

// extractRepoRefsFromKeywordResults returns deduplicated repo refs from keyword tool output.
func extractRepoRefsFromKeywordResults(result *mcp.CallToolResult, limit int) []string {
	if limit <= 0 {
		return nil
	}
	hits := decodeKeywordSearchHits(result)
	repoRefs := make([]string, 0, limit)
	seen := map[string]struct{}{}
	for _, hit := range hits {
		repoRef := strings.TrimSpace(hit.RepoRef)
		if repoRef == "" {
			continue
		}
		if _, exists := seen[repoRef]; exists {
			continue
		}
		seen[repoRef] = struct{}{}
		repoRefs = append(repoRefs, repoRef)
		if len(repoRefs) >= limit {
			break
		}
	}
	return repoRefs
}

// decodeKeywordSearchHits parses hylla.search.keyword payloads from MCP call content.
func decodeKeywordSearchHits(result *mcp.CallToolResult) []mcpKeywordSearchHit {
	if result == nil {
		return nil
	}
	type keywordResult struct {
		ID      string `json:"id"`
		RepoRef string `json:"repo_ref"`
	}
	type keywordEnvelope struct {
		GraphRef string          `json:"graph_ref"`
		Results  []keywordResult `json:"results"`
	}
	out := make([]mcpKeywordSearchHit, 0)
	decode := func(raw []byte) {
		var payload keywordEnvelope
		if err := json.Unmarshal(raw, &payload); err != nil {
			return
		}
		if len(payload.Results) == 0 {
			return
		}
		for _, item := range payload.Results {
			out = append(out, mcpKeywordSearchHit{
				GraphRef: strings.TrimSpace(payload.GraphRef),
				RepoRef:  strings.TrimSpace(item.RepoRef),
				NodeID:   strings.TrimSpace(item.ID),
			})
		}
	}
	for _, content := range result.Content {
		text := strings.TrimSpace(mcp.GetTextFromContent(content))
		if text == "" {
			continue
		}
		decode([]byte(text))
	}
	if len(out) > 0 {
		return out
	}
	if result.StructuredContent == nil {
		return nil
	}
	raw, err := json.Marshal(result.StructuredContent)
	if err != nil {
		return nil
	}
	decode(raw)
	return out
}

// queryAsksForCount heuristically detects requests that need a graph-wide count query.
func queryAsksForCount(query string) bool {
	value := strings.ToLower(strings.TrimSpace(query))
	if value == "" {
		return false
	}
	markers := []string{
		"how many",
		"node count",
		"count nodes",
		"count of nodes",
		"total nodes",
		"number of nodes",
		"count(",
		"return count",
	}
	for _, marker := range markers {
		if strings.Contains(value, marker) {
			return true
		}
	}
	return false
}

// mcpToolArgString safely renders a string-like MCP argument from an argument map.
func mcpToolArgString(args map[string]any, key string) string {
	if args == nil {
		return ""
	}
	value, ok := args[key]
	if !ok || value == nil {
		return ""
	}
	switch typed := value.(type) {
	case string:
		return strings.TrimSpace(typed)
	case fmt.Stringer:
		return strings.TrimSpace(typed.String())
	default:
		return strings.TrimSpace(fmt.Sprintf("%v", typed))
	}
}

// fallbackText returns fallback when the preferred value is blank.
func fallbackText(preferred string, fallback string) string {
	preferred = strings.TrimSpace(preferred)
	if preferred != "" {
		return preferred
	}
	return strings.TrimSpace(fallback)
}

// findMCPInstance returns the running instance matching a stable ID.
func (s *tuiService) findMCPInstance(id string) *mcpInstance {
	if s == nil || s.session == nil {
		return nil
	}
	id = strings.TrimSpace(id)
	if id == "" {
		return nil
	}
	for _, instance := range s.session.mcpInstances {
		if instance == nil {
			continue
		}
		if instance.ID == id {
			return instance
		}
	}
	return nil
}

// initializeMCPClient starts and initializes an MCP client session.
func initializeMCPClient(ctx context.Context, client mcpToolClient) error {
	if client == nil {
		return fmt.Errorf("mcp client is nil")
	}
	if err := client.Start(ctx); err != nil {
		return err
	}
	initReq := mcp.InitializeRequest{}
	initReq.Params.ProtocolVersion = mcp.LATEST_PROTOCOL_VERSION
	initReq.Params.ClientInfo = mcp.Implementation{
		Name:    "hylla-tui-chat",
		Version: "dev",
	}
	initReq.Params.Capabilities = mcp.ClientCapabilities{}
	_, err := client.Initialize(ctx, initReq)
	return err
}

// mcpBaseURL normalizes listen/endpoint values into an MCP base URL.
func mcpBaseURL(listenAddr string, endpoint string) string {
	listenAddr = strings.TrimSpace(listenAddr)
	if strings.HasPrefix(listenAddr, ":") {
		listenAddr = "127.0.0.1" + listenAddr
	}
	if !strings.HasPrefix(listenAddr, "http://") && !strings.HasPrefix(listenAddr, "https://") {
		listenAddr = "http://" + listenAddr
	}
	endpoint = "/" + strings.TrimLeft(strings.TrimSpace(endpoint), "/")
	if endpoint == "/" {
		endpoint = "/mcp"
	}
	return strings.TrimRight(listenAddr, "/") + endpoint
}

// flattenMCPToolResult converts tool content into plain text for prompt injection/logging.
func flattenMCPToolResult(result *mcp.CallToolResult) string {
	if result == nil {
		return "_no MCP tool output_"
	}
	parts := make([]string, 0, len(result.Content)+1)
	for _, content := range result.Content {
		text := strings.TrimSpace(mcp.GetTextFromContent(content))
		if text == "" {
			raw, err := json.Marshal(content)
			if err == nil {
				text = string(raw)
			}
		}
		text = strings.TrimSpace(text)
		if text != "" {
			parts = append(parts, text)
		}
	}
	if len(parts) == 0 && result.StructuredContent != nil {
		raw, err := json.Marshal(result.StructuredContent)
		if err == nil && len(raw) > 0 {
			parts = append(parts, string(raw))
		}
	}
	if len(parts) == 0 {
		return "_no MCP tool output_"
	}
	return strings.Join(parts, "\n")
}

// normalizedGraphRefs deduplicates graph refs while preserving order.
func normalizedGraphRefs(graphRefs []string, defaultGraph string) []string {
	refs := dedupeStringList(graphRefs)
	if len(refs) > 0 {
		return refs
	}
	defaultGraph = strings.TrimSpace(defaultGraph)
	if defaultGraph == "" {
		return nil
	}
	return []string{defaultGraph}
}

// dedupeStringList trims and deduplicates values while preserving first-seen order.
func dedupeStringList(values []string) []string {
	seen := map[string]struct{}{}
	out := make([]string, 0, len(values))
	for _, value := range values {
		value = strings.TrimSpace(value)
		if value == "" {
			continue
		}
		if _, ok := seen[value]; ok {
			continue
		}
		seen[value] = struct{}{}
		out = append(out, value)
	}
	return out
}

// InspectInstances returns running inspect runs.
func (s *tuiService) InspectInstances() []tui.InspectInstance {
	if s == nil || s.session == nil {
		return nil
	}
	instances := make([]tui.InspectInstance, 0, len(s.session.inspectRuns))
	for _, instance := range s.session.inspectRuns {
		if instance == nil {
			continue
		}
		instances = append(instances, tui.InspectInstance{
			ID:        instance.ID,
			StartedAt: instance.StartedAt,
			Status:    "running",
			Logs:      instance.Logs,
			Done:      instance.Done,
		})
	}
	return instances
}

// StartInspect launches an ingest job with log buffering.
func (s *tuiService) StartInspect(ctx context.Context, plan tui.InspectPlan) (*tui.InspectInstance, error) {
	if s == nil || s.session == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	s.logInfo("tui inspect start requested", "repo_dir", plan.RepoDir, "repo_url", plan.RepoURL, "graph_ref", plan.GraphRef, "enrich", plan.Enrich, "run_id", plan.RunID)
	s.refreshDgraphOverrides(ctx)
	s.session.nextInspectID++
	instanceID := fmt.Sprintf("inspect-%02d", s.session.nextInspectID)
	logs := newLogBuffer(2000)
	writer, logCloser, err := CombineLogOutputs(logs, s.runner.config.CLI.LogFile)
	if err != nil {
		return nil, err
	}
	log := logger.New(writer)
	log.SetPrefix(instanceID)
	runner := NewRunner(log, s.runner.storage, s.runner.config, s.runner.schema, s.runner.options)
	options := inspectOptionsFromPlan(plan)
	if _, err := resolveInspectDgraphTarget(s.runner.config, options); err != nil {
		if logCloser != nil {
			_ = logCloser.Close()
		}
		return nil, mapDgraphUnavailable(err)
	}
	done := make(chan error, 1)
	go func() {
		err := runner.runInspectWithOptions(ctx, options)
		if logCloser != nil {
			_ = logCloser.Close()
		}
		done <- mapDgraphUnavailable(err)
	}()
	instance := &inspectInstance{
		ID:        instanceID,
		StartedAt: time.Now(),
		Logs:      logs,
		Done:      done,
	}
	s.session.inspectRuns = append(s.session.inspectRuns, instance)
	return &tui.InspectInstance{
		ID:        instance.ID,
		StartedAt: instance.StartedAt,
		Status:    "running",
		Logs:      instance.Logs,
		Done:      instance.Done,
	}, nil
}

// LLMConfigReport returns the resolved LLM configuration report.
func (s *tuiService) LLMConfigReport(_ context.Context) (string, error) {
	if s == nil || s.runner == nil {
		return "", fmt.Errorf("tui service is not initialized")
	}
	return buildLLMConfigReport(s.runner.config)
}

// ResolveRepoVersion loads version metadata for a GitHub repo URL.
func (s *tuiService) ResolveRepoVersion(ctx context.Context, repoURL string, runID string) (tui.RepoVersionOptions, error) {
	if s == nil || s.runner == nil {
		return tui.RepoVersionOptions{}, fmt.Errorf("tui service is not initialized")
	}
	s.logDebug("tui resolve repo version", "repo_url", repoURL, "run_id", runID)
	runID = strings.TrimSpace(runID)
	if runID == "" {
		runID = fmt.Sprintf("inspect-%s", time.Now().UTC().Format("20060102T150405Z"))
	}
	source, err := resolveRepoSource(repoSourceOptions{
		RepoURL: strings.TrimSpace(repoURL),
		RunID:   runID,
		TempDir: resolveIngestTempBase(s.runner.config),
	})
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	latestRelease := ""
	if source.RepoURL != "" {
		release, err := latestGitHubRelease(ctx, source.Owner, source.Name)
		if err != nil {
			s.logWarn("github latest release lookup failed", "err", err, "repo_url", source.RepoURL)
		} else {
			latestRelease = release
		}
	}
	latestTag, err := gitLatestTag(ctx, source.RepoRoot)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	latestSemver, err := gitLatestSemverTag(ctx, source.RepoRoot)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	return tui.RepoVersionOptions{
		RunID:         runID,
		LatestRelease: strings.TrimSpace(latestRelease),
		LatestTag:     strings.TrimSpace(latestTag),
		LatestSemver:  strings.TrimSpace(latestSemver),
		Versioned:     supportsVersionSelection(latestRelease, latestSemver),
	}, nil
}

// SearchContext runs a keyword-only search for chat context.
func (s *tuiService) SearchContext(ctx context.Context, req tui.SearchRequest) ([]tui.SearchResult, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	s.logDebug("tui chat context search", "graph_refs", req.GraphRefs, "query_len", len(strings.TrimSpace(req.Query)), "limit", req.Limit)
	server, err := newMCPServer(s.runner.logger, s.runner.storage, s.runner.config, s.runner.schema, s.runner.options)
	if err != nil {
		return nil, err
	}
	results := []tui.SearchResult{}
	graphRefs := append([]string{}, req.GraphRefs...)
	if len(graphRefs) == 0 {
		graphRefs = []string{strings.TrimSpace(s.runner.config.MCP.DefaultGraph)}
	}
	for _, graphRef := range graphRefs {
		graphRef = strings.TrimSpace(graphRef)
		if graphRef == "" {
			continue
		}
		graph := server.registry.graphs[graphRef]
		if graph == nil {
			return nil, fmt.Errorf("graph %q not found", graphRef)
		}
		exec, err := server.executeKeywordSearch(ctx, graph, graph.storage, core.RepoRef{}, strings.TrimSpace(req.Query), nil, "any", req.Limit)
		if err != nil {
			return nil, mapDgraphUnavailable(err)
		}
		s.logDebug("tui chat context search graph hits", "graph_ref", graphRef, "hits", len(exec.Hits))
		for _, hit := range exec.Hits {
			results = append(results, tui.SearchResult{
				GraphRef:  graphRef,
				NodeType:  hit.Node.NodeType,
				RepoRef:   hit.Node.RepoRef,
				FilePath:  hit.Node.FilePath,
				BlockKind: hit.Node.BlockKind,
				Summary:   hit.Node.Summary,
				Docstring: hit.Node.Docstring,
			})
		}
	}
	s.logDebug("tui chat context search completed", "graph_refs", graphRefs, "result_count", len(results))
	return results, nil
}

// ChatCompletion executes a chat completion using the provider registry.
func (s *tuiService) ChatCompletion(ctx context.Context, req tui.ChatRequest) (string, error) {
	if s == nil || s.runner == nil {
		return "", fmt.Errorf("tui service is not initialized")
	}
	s.logDebug("tui chat completion requested", "provider_ref", req.ProviderRef, "model", req.Model, "prompt_len", len(strings.TrimSpace(req.Prompt)))
	factory := newProviderFactory(s.runner.logger, s.runner.config)
	ref := strings.TrimSpace(req.ProviderRef)
	if ref == "" {
		ref = strings.TrimSpace(s.runner.config.Chat.ProviderRef)
	}
	if ref == "" {
		ref = strings.TrimSpace(s.runner.config.Enrichment.ProviderRef)
	}
	port, _, err := factory.buildSummaryProvider(ref)
	if err != nil {
		return "", err
	}
	model := strings.TrimSpace(req.Model)
	if model == "" {
		model = strings.TrimSpace(s.runner.config.Chat.Model)
	}
	if model == "" {
		model = strings.TrimSpace(s.runner.config.Enrichment.Model)
	}
	timeout := req.Timeout
	if timeout == 0 {
		timeout = s.runner.config.Enrichment.Timeout
	}
	summaryReq := core.SummaryRequest{
		Model:       model,
		Prompt:      req.Prompt,
		Timeout:     timeout,
		MaxTokens:   req.MaxTokens,
		Temperature: req.Temperature,
		Schema:      req.Schema,
	}
	var result core.SummaryResult
	streamingEnabled := req.Stream != nil && req.Schema == nil
	if streamingEnabled {
		if streamingPort, ok := port.(summaryStreamingPort); ok {
			result, err = streamingPort.SummarizeStream(ctx, summaryReq, func(delta string) error {
				if req.Stream == nil || delta == "" {
					return nil
				}
				req.Stream(delta)
				return nil
			})
		} else {
			result, err = port.Summarize(ctx, summaryReq)
		}
	} else {
		result, err = port.Summarize(ctx, summaryReq)
	}
	if err != nil {
		return "", normalizeTUIChatProviderError(err)
	}
	text := strings.TrimSpace(result.Text)
	s.logDebug("tui chat completion response", "provider_ref", ref, "model", model, "response_len", len(text), "response_preview", truncateForLog(text, 280))
	if text == "" {
		s.logWarn("tui chat completion returned empty text", "provider_ref", ref, "model", model)
		return "", fmt.Errorf("provider returned no response text")
	}
	return text, nil
}

// normalizeTUIChatProviderError rewrites provider errors into clearer UI-facing classes.
func normalizeTUIChatProviderError(err error) error {
	if err == nil {
		return nil
	}
	lower := strings.ToLower(strings.TrimSpace(err.Error()))
	if isTUIChatContextWindowError(lower) {
		return fmt.Errorf("provider context window exceeded: %w", err)
	}
	return err
}

// isTUIChatContextWindowError reports whether an error message indicates context/token window exhaustion.
func isTUIChatContextWindowError(lower string) bool {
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

// truncateForLog returns a bounded, single-line preview suitable for debug logs.
func truncateForLog(value string, limit int) string {
	value = strings.TrimSpace(value)
	if limit <= 0 {
		limit = 160
	}
	value = strings.ReplaceAll(value, "\n", "\\n")
	runes := []rune(value)
	if len(runes) <= limit {
		return value
	}
	return string(runes[:limit]) + "..."
}

// EnvPath returns the Hylla env file path.
func (s *tuiService) EnvPath() (string, error) {
	return resolveHyllaEnvPath()
}

// ReadEnvFile reads the Hylla env file entries.
func (s *tuiService) ReadEnvFile() (map[string]string, error) {
	envPath, err := resolveHyllaEnvPath()
	if err != nil {
		return nil, err
	}
	if !fileExists(envPath) {
		return map[string]string{}, nil
	}
	return readEnvFile(envPath)
}

// UpsertEnvEntry writes a key/value pair to the Hylla env file.
func (s *tuiService) UpsertEnvEntry(key, value string) error {
	return upsertEnvEntry(strings.TrimSpace(key), value)
}

// inspectOptionsFromPlan converts a TUI plan into inspect options.
func inspectOptionsFromPlan(plan tui.InspectPlan) inspectOptions {
	repoDir := strings.TrimSpace(plan.RepoDir)
	repoURL := strings.TrimSpace(plan.RepoURL)
	if repoDir != "" && repoURL != "" {
		repoDir = ""
	}
	options := inspectOptions{
		RepoDir:    repoDir,
		RepoURL:    repoURL,
		GraphRef:   strings.TrimSpace(plan.GraphRef),
		DgraphAddr: strings.TrimSpace(plan.DgraphAddr),
		Enrich:     plan.Enrich,
		Ref:        strings.TrimSpace(plan.Ref),
		Version:    strings.TrimSpace(plan.Version),
		RunID:      strings.TrimSpace(plan.RunID),
	}
	if plan.AdvancedSet {
		options.RepoID = strings.TrimSpace(plan.Advanced.RepoID)
		options.Branch = strings.TrimSpace(plan.Advanced.Branch)
		options.Commit = strings.TrimSpace(plan.Advanced.Commit)
		options.SummaryProvider = strings.TrimSpace(plan.Advanced.SummaryProvider)
		options.SummaryModel = strings.TrimSpace(plan.Advanced.SummaryModel)
		options.EmbeddingModel = strings.TrimSpace(plan.Advanced.EmbeddingModel)
	}
	return options
}

func mapDgraphUnavailable(err error) error {
	if err == nil {
		return nil
	}
	var unavailable *dgraphUnavailableError
	if errors.As(err, &unavailable) {
		return tui.NewDgraphUnavailableError(unavailable.addr)
	}
	message := err.Error()
	if strings.Contains(message, "dgraph address is empty") ||
		strings.Contains(message, "missing dgraph addr") ||
		strings.Contains(message, "no dgraph graphs available") {
		return tui.NewDgraphUnavailableError("")
	}
	return err
}
