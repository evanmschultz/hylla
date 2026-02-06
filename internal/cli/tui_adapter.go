// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/cli/tui"
	"github.com/evanmschultz/hylla/internal/core"
)

// tuiService adapts Runner behavior for the Bubble Tea TUI.
type tuiService struct {
	runner  *Runner
	session *tuiSession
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
	s.session.nextMCPID++
	instanceID := fmt.Sprintf("mcp-%02d", s.session.nextMCPID)
	logs := newLogBuffer(2000)
	log := logger.New(logs)
	log.SetPrefix(instanceID)
	runtime, err := s.runner.buildMCPRuntime(ctx, options, log)
	if err != nil {
		return nil, mapDgraphUnavailable(err)
	}
	if err := ensureTCPAddrAvailable(runtime.listenAddr); err != nil {
		return nil, err
	}
	errCh := make(chan error, 1)
	go func() {
		errCh <- runtime.httpServer.Start(runtime.listenAddr)
	}()
	instance := &mcpInstance{
		ID:         instanceID,
		Options:    options,
		ListenAddr: runtime.listenAddr,
		Endpoint:   runtime.endpoint,
		StartedAt:  time.Now(),
		Logs:       logs,
		logger:     log,
		errCh:      errCh,
		server:     runtime.httpServer,
	}
	s.session.mcpInstances = append(s.session.mcpInstances, instance)
	return &tui.MCPInstance{
		ID:         instance.ID,
		ListenAddr: instance.ListenAddr,
		Endpoint:   instance.Endpoint,
		StartedAt:  instance.StartedAt,
		Status:     instance.status(),
		Logs:       instance.Logs,
	}, nil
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
			StartedAt:  instance.StartedAt,
			Status:     instance.status(),
			Logs:       instance.Logs,
		})
	}
	return instances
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
	s.refreshDgraphOverrides(ctx)
	s.session.nextInspectID++
	instanceID := fmt.Sprintf("inspect-%02d", s.session.nextInspectID)
	logs := newLogBuffer(2000)
	log := logger.New(logs)
	log.SetPrefix(instanceID)
	runner := NewRunner(log, s.runner.storage, s.runner.config, s.runner.schema, s.runner.options)
	options := inspectOptionsFromPlan(plan)
	if _, err := resolveInspectDgraphTarget(s.runner.config, options); err != nil {
		return nil, mapDgraphUnavailable(err)
	}
	done := make(chan error, 1)
	go func() {
		err := runner.runInspectWithOptions(ctx, options)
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
			s.runner.logger.Warn("github latest release lookup failed", "err", err, "repo_url", source.RepoURL)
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
		exec, err := server.executeKeywordSearch(ctx, graph, graph.storage, core.RepoRef{}, strings.TrimSpace(req.Query), []string{"docstring"}, "any", req.Limit)
		if err != nil {
			return nil, mapDgraphUnavailable(err)
		}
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
	return results, nil
}

// ChatCompletion executes a chat completion using the provider registry.
func (s *tuiService) ChatCompletion(ctx context.Context, req tui.ChatRequest) (string, error) {
	if s == nil || s.runner == nil {
		return "", fmt.Errorf("tui service is not initialized")
	}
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
	return result.Text, nil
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
