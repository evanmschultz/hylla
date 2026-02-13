// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"sort"
	"strings"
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
)

// tuiService adapts Runner behavior for the Bubble Tea TUI.
type tuiService struct {
	runner  *Runner
	session *tuiSession
}

// mcpToolClient captures the MCP client operations used by graph chat.
type mcpToolClient interface {
	// Start initializes the transport.
	Start(ctx context.Context) error
	// Initialize negotiates protocol capabilities.
	Initialize(ctx context.Context, request mcp.InitializeRequest) (*mcp.InitializeResult, error)
	// CallTool executes an MCP tool call.
	CallTool(ctx context.Context, request mcp.CallToolRequest) (*mcp.CallToolResult, error)
	// Close releases transport resources.
	Close() error
}

var newMCPToolClient = func(baseURL string) (mcpToolClient, error) {
	return mcpclient.NewStreamableHttpClient(baseURL)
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
		if serveErr != nil {
			log.Warn("tui mcp server exited", "instance_id", instanceID, "listen_addr", runtime.listenAddr, "err", serveErr)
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
	toolContext, err := s.collectMCPToolContext(ctx, instanceIDs, query)
	if err != nil {
		return "", err
	}
	prompt := strings.TrimSpace(req.Prompt)
	if prompt == "" {
		prompt = query
	}
	finalPrompt := "You are a Hylla graph assistant. Use MCP tool outputs as primary evidence.\n\n" +
		"MCP tool output:\n" + toolContext + "\n\n" +
		"Conversation:\n" + prompt
	return s.ChatCompletion(ctx, tui.ChatRequest{
		ProviderRef: req.ProviderRef,
		Model:       req.Model,
		Prompt:      finalPrompt,
		MaxTokens:   req.MaxTokens,
		Temperature: req.Temperature,
		Timeout:     req.Timeout,
	})
}

// collectMCPToolContext gathers search snippets from selected MCP server instances.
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
			results := make([]string, 0, len(graphRefs))
			for _, graphRef := range graphRefs {
				args := map[string]any{
					"query": query,
					"limit": 6,
				}
				if strings.TrimSpace(graphRef) != "" {
					args["graph_ref"] = graphRef
				}
				callReq := mcp.CallToolRequest{
					Params: mcp.CallToolParams{
						Name:      "hylla.search.keyword",
						Arguments: args,
					},
				}
				callResult, err := client.CallTool(ctx, callReq)
				if err != nil {
					return "", fmt.Errorf("MCP tool call hylla.search.keyword failed on %q: %w", instanceID, err)
				}
				rendered := flattenMCPToolResult(callResult)
				label := strings.TrimSpace(graphRef)
				if label == "" {
					label = "<default>"
				}
				results = append(results, fmt.Sprintf("graph_ref=%s\n%s", label, rendered))
				s.logDebug(
					"tui mcp chat tool call completed",
					"instance_id", instanceID,
					"graph_ref", label,
					"query_len", len(query),
					"output_len", len(rendered),
				)
			}
			return fmt.Sprintf("MCP %s (%s%s)\n%s", instanceID, instance.ListenAddr, instance.Endpoint, strings.Join(results, "\n\n")), nil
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
	result, err := port.Summarize(ctx, core.SummaryRequest{
		Model:       model,
		Prompt:      req.Prompt,
		Timeout:     timeout,
		MaxTokens:   req.MaxTokens,
		Temperature: req.Temperature,
	})
	if err != nil {
		return "", err
	}
	text := strings.TrimSpace(result.Text)
	s.logDebug("tui chat completion response", "provider_ref", ref, "model", model, "response_len", len(text), "response_preview", truncateForLog(text, 280))
	if text == "" {
		s.logWarn("tui chat completion returned empty text", "provider_ref", ref, "model", model)
		return "", fmt.Errorf("provider returned no response text")
	}
	return text, nil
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
