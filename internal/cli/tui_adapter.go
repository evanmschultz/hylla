// Package cli wires CLI commands to application services.
package cli

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/BurntSushi/toml"
	"github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/cli/tui"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/resources/llm"
	mcpclient "github.com/mark3labs/mcp-go/client"
	mcptransport "github.com/mark3labs/mcp-go/client/transport"
	"github.com/mark3labs/mcp-go/mcp"
	"github.com/muesli/termenv"
)

const (
	// tuiMCPStartTimeout bounds MCP startup preflight to keep the UI responsive.
	tuiMCPStartTimeout = 20 * time.Second
	// tuiMCPReadyProbeAttemptTimeout bounds one readiness attempt (initialize + tools/list).
	tuiMCPReadyProbeAttemptTimeout = 2 * time.Second
	// tuiMCPReadyProbeInitialBackoff is the first readiness retry delay.
	tuiMCPReadyProbeInitialBackoff = 100 * time.Millisecond
	// tuiMCPReadyProbeMaxBackoff caps readiness retry delay growth.
	tuiMCPReadyProbeMaxBackoff = 1 * time.Second
	// tuiMCPToolSessionOpenTimeout bounds MCP client open/handshake during chat.
	tuiMCPToolSessionOpenTimeout = 12 * time.Second
	// tuiMCPToolSessionRetryInitialBackoff is the first chat session open retry delay.
	tuiMCPToolSessionRetryInitialBackoff = 100 * time.Millisecond
	// tuiMCPToolSessionRetryMaxBackoff caps chat session open retry delay growth.
	tuiMCPToolSessionRetryMaxBackoff = 1 * time.Second
	// tuiMCPAttachProbeTimeout bounds auto-attach endpoint probing for external MCP instances.
	tuiMCPAttachProbeTimeout = 1 * time.Second
	// tuiMCPAttachLogTailBytes caps external attached log bootstrap reads.
	tuiMCPAttachLogTailBytes = 256 * 1024
	// tuiMCPChatPlannerDefaultOutputTokens is used when chat max_tokens is unset.
	tuiMCPChatPlannerDefaultOutputTokens = core.DefaultChatMaxTokens
	// tuiMCPChatPlannerCompletionTokenCap caps per-step planner completion output for latency control.
	tuiMCPChatPlannerCompletionTokenCap = 2048
	// tuiMCPChatFinalSynthesisTokenCap caps final synthesis output tokens for latency control.
	tuiMCPChatFinalSynthesisTokenCap = 3072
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

// mcpInitClient captures the shared MCP startup/initialize operations used by both tool and notification sessions.
type mcpInitClient interface {
	// Start initializes the transport.
	Start(ctx context.Context) error
	// Initialize negotiates protocol capabilities.
	Initialize(ctx context.Context, request mcp.InitializeRequest) (*mcp.InitializeResult, error)
}

// mcpNotificationClient captures the notification-capable MCP client operations used for attached external progress.
type mcpNotificationClient interface {
	// Start initializes the transport.
	Start(ctx context.Context) error
	// Initialize negotiates protocol capabilities.
	Initialize(ctx context.Context, request mcp.InitializeRequest) (*mcp.InitializeResult, error)
	// OnNotification registers one notification handler.
	OnNotification(handler func(notification mcp.JSONRPCNotification))
	// Close releases transport resources.
	Close() error
}

var newMCPNotificationClient = func(baseURL string) (mcpNotificationClient, error) {
	return mcpclient.NewStreamableHttpClient(baseURL, mcptransport.WithContinuousListening())
}

// tuiChatCompletion executes one chat completion request and is overrideable in tests.
var tuiChatCompletion = func(s *tuiService, ctx context.Context, req tui.ChatRequest) (string, error) {
	return s.ChatCompletion(ctx, req)
}

// resolveRepoVersionForInspectStart resolves repo version metadata for inspect starts.
var resolveRepoVersionForInspectStart = func(s *tuiService, ctx context.Context, repoURL string, runID string, branch string) (tui.RepoVersionOptions, error) {
	return s.ResolveRepoVersion(ctx, repoURL, runID, branch)
}

// resolveRepoSourceForInspectStart resolves repo source details for inspect starts.
var resolveRepoSourceForInspectStart = func(options repoSourceOptions) (repoSource, error) {
	return resolveRepoSource(options)
}

// resolveCommitHashForInspectStart resolves one concrete commit for inspect starts.
var resolveCommitHashForInspectStart = resolveCommitHash

// gitMetadataForInspectStart resolves branch and commit metadata for inspect starts.
var gitMetadataForInspectStart = gitMetadata

// startInspectRunForBatch launches one child inspect run for batch orchestration and is overrideable in tests.
var startInspectRunForBatch = func(s *tuiService, ctx context.Context, plan tui.InspectPlan, title string, includeFileLog bool, aggregate io.Writer) (*inspectInstance, error) {
	return s.startInspectRun(ctx, plan, title, includeFileLog, aggregate)
}

// errPlannerRepoOverviewNeedsRepoList signals repo.overview expansion requires prior repo.list evidence.
var errPlannerRepoOverviewNeedsRepoList = errors.New("hylla.artifact.overview requires artifact_ref from prior hylla.artifact.list output")

// summaryStreamingPort describes enrichment providers that can stream text deltas.
type summaryStreamingPort interface {
	// SummarizeStream streams one summary response while yielding text deltas.
	SummarizeStream(ctx context.Context, req core.SummaryRequest, onDelta func(string) error) (core.SummaryResult, error)
}

// tuiSession tracks running MCP servers and ingest jobs for the TUI.
type tuiSession struct {
	mu                 sync.RWMutex
	runner             *Runner
	startedAt          time.Time
	mcpInstances       []*mcpInstance
	nextMCPID          int
	inspectRuns        []*inspectInstance
	nextInspectID      int
	graphAddrOverrides map[string]string
	workspaceLogs      logSource
	workspaceLogPath   string
}

// inspectInstance tracks a running inspect job.
type inspectInstance struct {
	ID              string
	Title           string
	StartedAt       time.Time
	Logs            logSource
	Done            chan error
	Cancel          context.CancelFunc
	External        bool
	PID             int
	LogFilePath     string
	RegistryKey     string
	mu              sync.RWMutex
	status          string
	progressSummary string
	batch           *inspectBatchState
}

// inspectBatchState tracks aggregate progress for a synthetic batch parent ingest.
type inspectBatchState struct {
	repoLabel string
	total     int
	started   int
	running   int
	completed int
	failed    int
	stopped   int
	childIDs  []string
}

// setStatus updates the ingest instance runtime status.
func (i *inspectInstance) setStatus(status string) {
	if i == nil {
		return
	}
	i.mu.Lock()
	defer i.mu.Unlock()
	i.status = strings.TrimSpace(status)
}

// statusValue returns the ingest instance runtime status with a safe default.
func (i *inspectInstance) statusValue() string {
	if i == nil {
		return ""
	}
	i.mu.RLock()
	defer i.mu.RUnlock()
	value := strings.TrimSpace(i.status)
	if value == "" {
		return "running"
	}
	return value
}

// displayStatusValue returns the row-facing status label, including live external progress when available.
func (i *inspectInstance) displayStatusValue() string {
	if i == nil {
		return ""
	}
	status := i.statusValue()
	i.mu.RLock()
	defer i.mu.RUnlock()
	summary := strings.TrimSpace(i.progressSummary)
	if summary == "" {
		return status
	}
	if status == "" {
		return summary
	}
	return status + " • " + summary
}

// titleValue returns the current display title for the ingest instance.
func (i *inspectInstance) titleValue() string {
	if i == nil {
		return ""
	}
	i.mu.RLock()
	defer i.mu.RUnlock()
	if i.batch != nil {
		repoLabel := strings.TrimSpace(i.batch.repoLabel)
		if repoLabel == "" {
			repoLabel = "batch"
		}
		return fmt.Sprintf(
			"Batch ingest %s (%d/%d finished, %d failed, %d stopped, %d running)",
			repoLabel,
			i.batch.completed,
			i.batch.total,
			i.batch.failed,
			i.batch.stopped,
			i.batch.running,
		)
	}
	return strings.TrimSpace(i.Title)
}

// newTUIService constructs a TUI service adapter.
func newTUIService(runner *Runner) *tuiService {
	service := &tuiService{
		runner: runner,
		session: &tuiSession{
			runner:             runner,
			startedAt:          time.Now().UTC(),
			graphAddrOverrides: map[string]string{},
		},
	}
	service.attachWorkspaceLogger()
	service.attachRuntimeMCPInstances()
	service.attachRuntimeMCPTaskProgress()
	service.syncRuntimeInspectInstances()
	return service
}

// StructuredModelAllowlist returns the current structured-output model allowlist.
func (s *tuiService) StructuredModelAllowlist() llm.StructuredModelAllowlist {
	if s == nil || s.runner == nil {
		return llm.StructuredModelAllowlist{}
	}
	return loadStructuredModelAllowlistFallback(s.runner.logger)
}

// attachWorkspaceLogger mirrors runner logs into a workspace-visible in-memory buffer.
func (s *tuiService) attachWorkspaceLogger() {
	if s == nil || s.session == nil || s.runner == nil || s.runner.logger == nil {
		return
	}
	mirrorLogs := newLogBuffer(4000)
	mirror := logger.New(mirrorLogs)
	mirror.SetProcessLogStyles()
	mirror.SetColorProfile(termenv.ColorProfile())
	if err := ApplyLogLevel(mirror, s.runner.config.CLI.LogLevel); err != nil {
		s.runner.logger.Warn("tui workspace log mirror level apply failed", "err", err)
	}
	s.runner.logger = newTeeLogger(s.runner.logger, mirror)
	s.session.workspaceLogPath = strings.TrimSpace(s.runner.config.CLI.LogFile)
	if s.session.workspaceLogPath != "" {
		s.session.workspaceLogs = newCompositeLogBuffer(
			newFileLogBuffer(tuiMCPAttachLogTailBytes, s.session.workspaceLogPath),
			mirrorLogs,
		)
	} else {
		s.session.workspaceLogs = mirrorLogs
	}
	s.runner.logger.Info("tui workspace logging attached", "log_file", s.session.workspaceLogPath)
}

// WorkspaceLogs returns workspace/application logs rendered in the process sidebar.
func (s *tuiService) WorkspaceLogs() []tui.WorkspaceLog {
	if s == nil || s.session == nil || s.session.workspaceLogs == nil {
		return nil
	}
	return []tui.WorkspaceLog{{
		ID:          "workspace",
		Title:       "Workspace logs",
		Status:      "running",
		LogFilePath: strings.TrimSpace(s.session.workspaceLogPath),
		Logs:        s.session.workspaceLogs,
	}}
}

// managedProcessLogPath resolves one per-process log file path when file logging is enabled.
func (s *tuiService) managedProcessLogPath(processID string) string {
	if s == nil || s.runner == nil {
		return ""
	}
	logFilePath := strings.TrimSpace(s.runner.config.CLI.LogFile)
	if logFilePath == "" {
		return ""
	}
	resolved, err := resolveProcessLogFilePath(logFilePath, processID)
	if err != nil {
		s.logWarn("tui process log path resolution failed", "process_id", processID, "log_file", logFilePath, "err", err)
		return logFilePath
	}
	return resolved
}

// externalProcessLogPaths returns the preferred log file candidates for externally managed rows.
func (s *tuiService) externalProcessLogPaths(processID string) []string {
	if s == nil || s.runner == nil {
		return nil
	}
	logFilePath := strings.TrimSpace(s.runner.config.CLI.LogFile)
	if logFilePath == "" {
		return nil
	}
	paths := make([]string, 0, 2)
	processLogPath, err := resolveProcessLogFilePath(logFilePath, processID)
	if err != nil {
		s.logWarn("tui external process log path resolution failed", "process_id", processID, "log_file", logFilePath, "err", err)
	} else {
		paths = append(paths, processLogPath)
	}
	resolved, err := resolveLogFilePath(logFilePath)
	if err != nil {
		s.logWarn("tui aggregate log path resolution failed", "process_id", processID, "log_file", logFilePath, "err", err)
		if len(paths) == 0 {
			return []string{logFilePath}
		}
		return paths
	}
	return append(paths, resolved)
}

// externalProcessLogPath resolves the best available log file path for externally managed rows.
func (s *tuiService) externalProcessLogPath(processID string) string {
	paths := s.externalProcessLogPaths(processID)
	if len(paths) == 0 {
		return ""
	}
	for _, path := range paths {
		if _, err := os.Stat(path); err == nil {
			return path
		} else if !errors.Is(err, os.ErrNotExist) {
			s.logWarn("tui external process log path stat failed", "process_id", processID, "path", path, "err", err)
		}
	}
	return paths[len(paths)-1]
}

// attachRuntimeMCPInstances attaches reachable runtime-managed MCP entries started by other processes.
func (s *tuiService) attachRuntimeMCPInstances() {
	if s == nil || s.session == nil || s.runner == nil {
		return
	}
	if strings.TrimSpace(s.runner.config.Meta.ConfigPath) == "" {
		return
	}
	registryPath, err := mcpRuntimeRegistryPathForConfig(s.runner.config)
	if err != nil {
		s.logWarn("tui mcp runtime attach path resolution failed", "err", err)
		return
	}
	registry, err := loadMCPRuntimeRegistry(registryPath)
	if err != nil {
		s.logWarn("tui mcp runtime attach load failed", "err", err, "path", registryPath)
		return
	}
	registry, err = pruneStaleMCPRuntimeRegistry(registryPath, registry)
	if err != nil {
		s.logWarn("tui mcp runtime prune failed", "err", err, "path", registryPath)
	}
	if len(registry.Instances) == 0 {
		return
	}
	keys := make([]string, 0, len(registry.Instances))
	for key := range registry.Instances {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	externalIndex := 1
	for _, key := range keys {
		entry := registry.Instances[key]
		if strings.TrimSpace(strings.ToLower(entry.Status)) != "running" {
			continue
		}
		listenAddr := normalizedMCPListenAddr(entry.ListenAddr)
		endpoint := normalizedMCPEndpoint(entry.Endpoint)
		if running := s.findRunningMCPInstanceByEndpoint(listenAddr, endpoint); running != nil {
			continue
		}
		baseURL := mcpBaseURL(listenAddr, endpoint)
		if !isRuntimeMCPBaseURLReachable(baseURL) {
			continue
		}
		instanceID := strings.TrimSpace(entry.ID)
		if instanceID == "" {
			instanceID = fmt.Sprintf("mcp-external-%02d", externalIndex)
			externalIndex++
		}
		startedAt := entry.StartedAt
		if startedAt.IsZero() {
			startedAt = time.Now().UTC()
		} else {
			startedAt = startedAt.UTC()
		}
		logPaths := s.externalProcessLogPaths(instanceID)
		s.session.mcpInstances = append(s.session.mcpInstances, &mcpInstance{
			ID:         instanceID,
			Managed:    false,
			Options:    mcpOptions{GraphRefs: append([]string{}, dedupeStringList(entry.GraphRefs)...)},
			ListenAddr: listenAddr,
			Endpoint:   endpoint,
			StartedAt:  startedAt,
			Logs:       newFileLogBuffer(tuiMCPAttachLogTailBytes, logPaths...),
			PID:        entry.PID,
			StatusHint: "running",
		})
		s.logInfo("tui mcp runtime attach succeeded", "instance_id", instanceID, "listen_addr", listenAddr, "endpoint", endpoint, "log_file", s.externalProcessLogPath(instanceID))
	}
	s.session.nextMCPID = maxMCPInstanceNumericID(s.session.mcpInstances)
}

// attachRuntimeMCPTaskProgress subscribes attached external MCP instances to task-progress notifications.
func (s *tuiService) attachRuntimeMCPTaskProgress() {
	if s == nil || s.session == nil || s.runner == nil {
		return
	}
	for _, instance := range s.session.mcpInstances {
		if instance == nil || instance.Managed || instance.isStopped() {
			continue
		}
		s.attachExternalMCPTaskProgress(instance)
	}
}

// attachExternalMCPTaskProgress opens one notification-capable MCP client for an externally managed instance.
func (s *tuiService) attachExternalMCPTaskProgress(instance *mcpInstance) {
	if s == nil || s.runner == nil || instance == nil {
		return
	}
	if instance.attachMCP != nil {
		return
	}
	baseURL := mcpBaseURL(instance.ListenAddr, instance.Endpoint)
	client, err := newMCPNotificationClient(baseURL)
	if err != nil {
		s.logWarn("tui mcp task progress attach connect failed", "instance_id", instance.ID, "base_url", baseURL, "err", err)
		return
	}
	registryPath, err := inspectRuntimeRegistryPathForConfig(s.runner.config)
	if err != nil {
		_ = client.Close()
		s.logWarn("tui mcp task progress attach registry path failed", "instance_id", instance.ID, "err", err)
		return
	}
	client.OnNotification(func(notification mcp.JSONRPCNotification) {
		if err := s.handleMCPTaskProgressNotification(registryPath, instance, notification); err != nil {
			s.logWarn("tui mcp task progress notification failed", "instance_id", instance.ID, "err", err)
		}
	})
	attachCtx, cancel := context.WithCancel(context.Background())
	openCtx, openCancel := context.WithTimeout(attachCtx, tuiMCPToolSessionOpenTimeout)
	defer openCancel()
	if err := initializeMCPClient(openCtx, client); err != nil {
		cancel()
		_ = client.Close()
		s.logWarn("tui mcp task progress attach initialize failed", "instance_id", instance.ID, "base_url", baseURL, "err", err)
		return
	}
	instance.attachMCP = client
	instance.attachStop = cancel
	s.logInfo("tui mcp task progress attach succeeded", "instance_id", instance.ID, "base_url", baseURL)
}

// handleMCPTaskProgressNotification applies one MCP task-progress notification to the external inspect runtime registry.
func (s *tuiService) handleMCPTaskProgressNotification(registryPath string, instance *mcpInstance, notification mcp.JSONRPCNotification) error {
	if s == nil {
		return nil
	}
	if strings.TrimSpace(notification.Method) != "hylla.task.progress" {
		return nil
	}
	raw, err := json.Marshal(notification.Params)
	if err != nil {
		return fmt.Errorf("marshal task progress notification params: %w", err)
	}
	var payload inspectTaskProgressNotification
	if err := json.Unmarshal(raw, &payload); err != nil {
		return fmt.Errorf("decode task progress notification: %w", err)
	}
	if err := updateInspectRuntimeRegistryTaskProgress(registryPath, payload); err != nil {
		return fmt.Errorf("update inspect runtime registry: %w", err)
	}
	s.logDebug(
		"tui mcp task progress notification applied",
		"instance_id", fallbackText(strings.TrimSpace(instance.ID), "external"),
		"task_id", strings.TrimSpace(payload.TaskID),
		"status", normalizeInspectRuntimeStatus(payload.Status),
		"progress", payload.Progress,
		"total", payload.Total,
		"message", strings.TrimSpace(payload.Message),
	)
	return nil
}

// seedLogBufferFromFileTail appends recent log-file bytes into a buffer for attached MCP log views.
func seedLogBufferFromFileTail(buffer *logBuffer, logFilePath string, maxBytes int64) error {
	if buffer == nil {
		return nil
	}
	logFilePath = strings.TrimSpace(logFilePath)
	if logFilePath == "" {
		return nil
	}
	resolved, err := resolveLogFilePath(logFilePath)
	if err != nil {
		return err
	}
	payload, err := readFileTail(resolved, maxBytes)
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	if len(payload) == 0 {
		return nil
	}
	_, err = buffer.Write(payload)
	return err
}

// readFileTail reads the trailing maxBytes bytes of one file.
func readFileTail(path string, maxBytes int64) ([]byte, error) {
	path = strings.TrimSpace(path)
	if path == "" {
		return nil, fmt.Errorf("file path is empty")
	}
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer func() {
		_ = file.Close()
	}()
	info, err := file.Stat()
	if err != nil {
		return nil, err
	}
	size := info.Size()
	if size <= 0 {
		return nil, nil
	}
	if maxBytes <= 0 || maxBytes > size {
		maxBytes = size
	}
	start := size - maxBytes
	if start < 0 {
		start = 0
	}
	if _, err := file.Seek(start, io.SeekStart); err != nil {
		return nil, err
	}
	return io.ReadAll(file)
}

// isMCPBaseURLReachable reports whether an MCP endpoint responds to initialize + tools/list.
func isMCPBaseURLReachable(baseURL string) bool {
	ctx, cancel := context.WithTimeout(context.Background(), tuiMCPAttachProbeTimeout)
	defer cancel()
	return probeMCPServerTools(ctx, baseURL) == nil
}

// maxMCPInstanceNumericID returns the largest `mcp-XX` style numeric suffix in the instance list.
func maxMCPInstanceNumericID(instances []*mcpInstance) int {
	maxID := 0
	for _, instance := range instances {
		if instance == nil {
			continue
		}
		id := strings.TrimSpace(instance.ID)
		if !strings.HasPrefix(id, "mcp-") {
			continue
		}
		suffix := strings.TrimPrefix(id, "mcp-")
		value, err := strconv.Atoi(suffix)
		if err != nil || value <= maxID {
			continue
		}
		maxID = value
	}
	return maxID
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

// logError emits an error log when the runner logger is configured.
func (s *tuiService) logError(message string, kv ...any) {
	if s == nil || s.runner == nil || s.runner.logger == nil {
		return
	}
	s.runner.logger.Error(message, kv...)
}

// Debug emits a debug log line for TUI screen-level instrumentation.
func (s *tuiService) Debug(message string, kv ...any) {
	s.logDebug(message, kv...)
}

// Info emits an info log line for TUI screen-level instrumentation.
func (s *tuiService) Info(message string, kv ...any) {
	s.logInfo(message, kv...)
}

// Warn emits a warning log line for TUI screen-level instrumentation.
func (s *tuiService) Warn(message string, kv ...any) {
	s.logWarn(message, kv...)
}

// Error emits an error log line for TUI screen-level instrumentation.
func (s *tuiService) Error(message string, kv ...any) {
	s.logError(message, kv...)
}

// Config returns the resolved configuration.
func (s *tuiService) Config() core.Config {
	if s == nil || s.runner == nil {
		return core.Config{}
	}
	return s.runner.config
}

// GraphList returns selectable graph targets for the explorer surface.
func (s *tuiService) GraphList(ctx context.Context) ([]tui.GraphOption, error) {
	return s.MCPGraphOptions(ctx)
}

// ListDgraphContainers returns Docker status for Dgraph containers.
func (s *tuiService) ListDgraphContainers(ctx context.Context) ([]tui.DgraphContainer, error) {
	statuses, err := listDgraphContainersFn(ctx)
	if err != nil {
		return nil, err
	}
	config := core.Config{}
	if s != nil && s.runner != nil {
		config = s.runner.config
	}
	strictMapping := hasConfiguredDgraphAddr(config)
	containers := make([]tui.DgraphContainer, 0, len(statuses))
	for _, status := range statuses {
		if strictMapping {
			addr := strings.TrimSpace(dgraphAddrFromPorts(status.Ports))
			if addr == "" {
				continue
			}
			if graphRef := strings.TrimSpace(preferredDgraphGraphRefForAddr(config, addr, "")); graphRef == "" {
				continue
			}
		}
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
	overrides := s.refreshDgraphOverrides(ctx)
	if len(overrides) == 0 {
		return nil, nil
	}
	result := make([]tui.GraphOption, 0, len(overrides))
	names := make([]string, 0, len(overrides))
	for name := range overrides {
		name = strings.TrimSpace(name)
		if name == "" {
			continue
		}
		names = append(names, name)
	}
	sort.Strings(names)
	for _, name := range names {
		addr := strings.TrimSpace(overrides[name])
		if addr == "" || !isValidDgraphAddr(addr) {
			continue
		}
		option := tui.GraphOption{
			Name:    name,
			Label:   fmt.Sprintf("%s (dgraph %s)", name, addr),
			Backend: "dgraph",
			Addr:    addr,
		}
		result = append(result, option)
	}
	return result, nil
}

func (s *tuiService) refreshDgraphOverrides(ctx context.Context) map[string]string {
	if s == nil || s.session == nil || s.runner == nil {
		return nil
	}
	overrides := map[string]string{}
	strictMapping := hasConfiguredDgraphAddr(s.runner.config)
	statuses, err := listDgraphContainersFn(ctx)
	if err == nil {
		sort.Slice(statuses, func(i, j int) bool {
			return strings.TrimSpace(statuses[i].Name) < strings.TrimSpace(statuses[j].Name)
		})
		for _, status := range statuses {
			if !isDgraphContainerRunning(status.Status) {
				continue
			}
			addr := dgraphAddrFromPorts(status.Ports)
			if strings.TrimSpace(addr) == "" {
				continue
			}
			fallbackGraphRef := strings.TrimSpace(status.Name)
			if strictMapping {
				fallbackGraphRef = ""
			}
			graphRef := preferredDgraphGraphRefForAddr(s.runner.config, addr, fallbackGraphRef)
			graphRef = strings.TrimSpace(graphRef)
			if graphRef == "" {
				continue
			}
			overrides[graphRef] = addr
		}
	}
	s.session.mu.Lock()
	s.session.graphAddrOverrides = overrides
	s.session.mu.Unlock()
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
		if name == "local" {
			s.runner.config.Dgraph.Addr = addr
		}
	}
}

// canonicalMCPGraphRefs rewrites selected graph refs to stable canonical keys.
func (s *tuiService) canonicalMCPGraphRefs(graphRefs []string) []string {
	refs := dedupeStringList(graphRefs)
	if len(refs) == 0 {
		return nil
	}
	if s == nil || s.runner == nil {
		return refs
	}
	canonical := make([]string, 0, len(refs))
	seen := map[string]struct{}{}
	for _, ref := range refs {
		next := strings.TrimSpace(ref)
		if next == "" {
			continue
		}
		addr, err := resolveGraphDgraphAddr(s.runner.config, next)
		if err == nil {
			mapped := strings.TrimSpace(preferredDgraphGraphRefForAddr(s.runner.config, addr, next))
			if mapped != "" {
				next = mapped
			}
		}
		if _, ok := seen[next]; ok {
			continue
		}
		seen[next] = struct{}{}
		canonical = append(canonical, next)
	}
	return canonical
}

// preferredDgraphGraphRefForAddr chooses a stable graph ref for a Dgraph address.
func preferredDgraphGraphRefForAddr(config core.Config, addr string, fallback string) string {
	addrKey := canonicalDgraphAddrKey(addr)
	fallback = strings.TrimSpace(fallback)
	if addrKey == "" {
		return fallback
	}
	candidates := map[string]struct{}{}
	addCandidate := func(name string, candidateAddr string) {
		name = strings.TrimSpace(name)
		if name == "" {
			return
		}
		if canonicalDgraphAddrKey(candidateAddr) != addrKey {
			return
		}
		candidates[name] = struct{}{}
	}
	addCandidate("local", strings.TrimSpace(config.Dgraph.Addr))
	for name, graph := range config.Graphs {
		if graphBackend(graph) != "dgraph" {
			continue
		}
		candidateAddr := strings.TrimSpace(graph.Addr)
		if candidateAddr == "" {
			candidateAddr = strings.TrimSpace(config.Dgraph.Addr)
		}
		addCandidate(name, candidateAddr)
	}
	if len(candidates) == 0 {
		return fallback
	}
	defaultGraph := strings.TrimSpace(config.MCP.DefaultGraph)
	if defaultGraph != "" {
		if _, ok := candidates[defaultGraph]; ok {
			return defaultGraph
		}
	}
	if _, ok := candidates["local"]; ok {
		return "local"
	}
	ordered := make([]string, 0, len(candidates))
	for name := range candidates {
		ordered = append(ordered, name)
	}
	sort.Strings(ordered)
	return ordered[0]
}

// hasConfiguredDgraphAddr reports whether config contains at least one valid Dgraph address.
func hasConfiguredDgraphAddr(config core.Config) bool {
	if isValidDgraphAddr(strings.TrimSpace(config.Dgraph.Addr)) {
		return true
	}
	for _, graph := range config.Graphs {
		if graphBackend(graph) != "dgraph" {
			continue
		}
		addr := strings.TrimSpace(graph.Addr)
		if addr == "" {
			addr = strings.TrimSpace(config.Dgraph.Addr)
		}
		if isValidDgraphAddr(addr) {
			return true
		}
	}
	return false
}

// canonicalDgraphAddrKey normalizes a Dgraph address for stable equality checks.
func canonicalDgraphAddrKey(addr string) string {
	host, port, err := dgraphHostPort(addr)
	if err != nil {
		return ""
	}
	host = normalizeLoopbackHost(strings.TrimSpace(strings.ToLower(host)))
	if host == "" {
		host = "localhost"
	}
	return host + ":" + strconv.Itoa(port)
}

// normalizeLoopbackHost collapses loopback aliases to localhost for address matching.
func normalizeLoopbackHost(host string) string {
	switch strings.TrimSpace(strings.ToLower(host)) {
	case "", "localhost", "127.0.0.1", "::1", "0.0.0.0":
		return "localhost"
	default:
		return strings.TrimSpace(strings.ToLower(host))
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
	selectedGraphRefs := s.canonicalMCPGraphRefs(opts.GraphRefs)
	options := mcpOptions{
		Transport:    "streamablehttp",
		ListenAddr:   strings.TrimSpace(opts.ListenAddr),
		EndpointPath: strings.TrimSpace(opts.Endpoint),
		GraphRefs:    append([]string{}, selectedGraphRefs...),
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
	writer, logCloser, err := CombineInteractiveLogOutputs(logs, s.runner.config.CLI.LogFile)
	if err != nil {
		return nil, err
	}
	log := logger.New(writer)
	log.SetProcessLogStyles()
	log.SetColorProfile(termenv.ColorProfile())
	if err := ApplyLogLevel(log, s.runner.config.CLI.LogLevel); err != nil {
		if logCloser != nil {
			_ = logCloser.Close()
		}
		return nil, fmt.Errorf("apply process log level: %w", err)
	}
	log.SetPrefix(instanceID)
	log.Debug("tui mcp start phase", "phase", "build_runtime", "instance_id", instanceID)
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
	log.Debug("tui mcp start phase", "phase", "serve", "instance_id", instanceID, "listen_addr", runtime.listenAddr, "endpoint", runtime.endpoint)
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
		Managed:    true,
		Options:    options,
		ListenAddr: runtime.listenAddr,
		Endpoint:   runtime.endpoint,
		StartedAt:  time.Now(),
		PID:        os.Getpid(),
		Logs:       logs,
		logger:     log,
		logCloser:  logCloser,
		errCh:      errCh,
		server:     runtime.httpServer,
	}
	baseURL := mcpBaseURL(runtime.listenAddr, runtime.endpoint)
	if err := waitForMCPServerReady(ctx, instanceID, baseURL, errCh); err != nil {
		s.logWarn("tui mcp start failed", "phase", "readiness", "instance_id", instanceID, "listen_addr", runtime.listenAddr, "endpoint", runtime.endpoint, "err", err)
		stopErr := instance.stop(context.Background())
		if stopErr != nil && !errors.Is(stopErr, http.ErrServerClosed) && !errors.Is(stopErr, context.Canceled) {
			s.logWarn("tui mcp readiness cleanup failed", "instance_id", instanceID, "err", stopErr)
		}
		return nil, fmt.Errorf("mcp startup failed during readiness probe: %w", err)
	}
	s.session.mcpInstances = append(s.session.mcpInstances, instance)
	s.syncMCPRuntimeAndClientConfig()
	s.logInfo("tui mcp started", "instance_id", instanceID, "listen_addr", runtime.listenAddr, "endpoint", runtime.endpoint, "graph_refs", instance.Options.GraphRefs)
	return &tui.MCPInstance{
		ID:          instance.ID,
		ListenAddr:  instance.ListenAddr,
		Endpoint:    instance.Endpoint,
		GraphRefs:   append([]string{}, instance.Options.GraphRefs...),
		StartedAt:   instance.StartedAt,
		Status:      instance.status(),
		LogFilePath: s.managedProcessLogPath(instance.ID),
		Logs:        instance.Logs,
	}, nil
}

// normalizedMCPListenAddr resolves MCP listen defaults used for deduplicating in-session instances.
func normalizedMCPListenAddr(value string) string {
	value = strings.TrimSpace(value)
	if value == "" {
		return defaultMCPListenAddr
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
	id = strings.TrimSpace(id)
	if id == "" {
		return fmt.Errorf("mcp instance id is required")
	}
	for _, instance := range s.session.mcpInstances {
		if instance == nil {
			continue
		}
		if instance.ID == id {
			s.logInfo("tui mcp stop requested", "instance_id", id)
			err := instance.stop(ctx)
			s.syncMCPRuntimeAndClientConfig()
			return err
		}
	}
	return fmt.Errorf("mcp instance %q not found", id)
}

// DismissMCP removes a terminal MCP server instance from the session process list.
func (s *tuiService) DismissMCP(_ context.Context, id string) error {
	if s == nil || s.session == nil {
		return fmt.Errorf("tui service is not initialized")
	}
	id = strings.TrimSpace(id)
	if id == "" {
		return fmt.Errorf("mcp instance id is required")
	}
	for index, instance := range s.session.mcpInstances {
		if instance == nil || strings.TrimSpace(instance.ID) != id {
			continue
		}
		status := strings.TrimSpace(strings.ToLower(instance.status()))
		if !isDismissableMCPStatus(status) {
			return fmt.Errorf("mcp instance %q is not terminal (status: %s)", id, fallbackText(status, "unknown"))
		}
		instance.closeAttachedMCPClient()
		s.session.mcpInstances = append(s.session.mcpInstances[:index], s.session.mcpInstances[index+1:]...)
		s.syncMCPRuntimeAndClientConfig()
		return nil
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
		logFilePath := s.managedProcessLogPath(instance.ID)
		if !instance.Managed {
			logFilePath = s.externalProcessLogPath(instance.ID)
		}
		instances = append(instances, tui.MCPInstance{
			ID:          instance.ID,
			ListenAddr:  instance.ListenAddr,
			Endpoint:    instance.Endpoint,
			GraphRefs:   append([]string{}, instance.Options.GraphRefs...),
			StartedAt:   instance.StartedAt,
			Status:      instance.status(),
			LogFilePath: logFilePath,
			Logs:        instance.Logs,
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
	GraphRefs  []string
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

// mcpPlannerStepState captures planner-reported step metadata for this turn.
type mcpPlannerStepState struct {
	Index int    `json:"index"`
	Total int    `json:"total"`
	Title string `json:"title"`
	Done  bool   `json:"done"`
}

// mcpToolPlannerResponse captures one planner step from the model.
type mcpToolPlannerResponse struct {
	Action         string              `json:"action"`
	Response       string              `json:"response"`
	ToolCalls      []mcpToolCallPlan   `json:"tool_calls"`
	Step           mcpPlannerStepState `json:"step"`
	StepBudgetHint *int                `json:"step_budget_hint,omitempty"`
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

// mcpRepoListRow captures one repo row returned by hylla.artifact.list for direct answers.
type mcpRepoListRow struct {
	InstanceID  string
	GraphRef    string
	ArtifactRef string
	Source      string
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
	// Keep tool evidence scoped to the current turn to avoid stale cross-turn reuse.
	history := make([]mcpToolExecutionRecord, 0)
	stepBudget := s.mcpPlannerStepBudget(len(catalog), req.Query, conversation, len(history))
	hardStepCap := s.mcpPlannerHardStepCap(stepBudget)
	toolCallLimit := s.mcpPlannerToolCallLimit()
	noProgressLimit := s.mcpPlannerNoProgressLimit()
	plannerSchema := mcpToolPlannerSchema()
	if cap(history) == 0 {
		history = make([]mcpToolExecutionRecord, 0, stepBudget*toolCallLimit)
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
	ensureRetryBudget := func(currentStep int) {
		if currentStep < stepBudget {
			return
		}
		if stepBudget >= hardStepCap {
			return
		}
		stepBudget = currentStep + 1
		if stepBudget > hardStepCap {
			stepBudget = hardStepCap
		}
	}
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
		s.logDebug(
			"tui mcp planner progress",
			"session_id", strings.TrimSpace(req.SessionID),
			"planner_step", plannerStep,
			"planner_step_budget", stepBudget,
			"event_step", progressStep,
			"stage", stage,
			"instance_id", strings.TrimSpace(instanceID),
			"tool_name", strings.TrimSpace(toolName),
			"detail", detail,
		)
		emitMCPChatProgress(req, tui.MCPChatProgress{
			Step:       progressStep,
			StepMax:    stepBudget,
			Stage:      stage,
			InstanceID: instanceID,
			ToolName:   toolName,
			Detail:     detail,
		})
	}
	for step := 1; step <= stepBudget; step++ {
		if step > hardStepCap {
			break
		}
		emitProgress(step, "plan", "planning tool actions", "", "")
		plannerPrompt := buildMCPPlannerPrompt(catalog, history, conversation, plannerFeedback)
		plannerFeedback = ""
		maxTokens := plannerCompletionTokenLimit(req.MaxTokens)
		plannerStart := time.Now()
		planText, err := s.runPlannerCompletion(ctx, req, plannerPrompt, maxTokens, &plannerSchema, false)
		s.logDebug(
			"tui mcp planner completion",
			"session_id", strings.TrimSpace(req.SessionID),
			"planner_step", step,
			"duration_ms", time.Since(plannerStart).Milliseconds(),
			"max_tokens", maxTokens,
			"has_error", err != nil,
		)
		if err != nil {
			emitProgress(step, "retry", "planner completion failed; retrying", "", "")
			plannerFeedback = fmt.Sprintf("Planner completion failed: %v. Return valid planner JSON or the complete final user answer now.", err)
			noProgressSteps++
			if noProgressSteps >= noProgressLimit {
				break
			}
			ensureRetryBudget(step)
			continue
		}
		plan, err := decodeMCPToolPlannerResponse(planText)
		if err != nil {
			s.logWarn("tui mcp planner response parse failed; retrying plain-text planner completion", "err", err, "step", step)
			retryText, retryErr := s.runPlannerCompletion(ctx, req, plannerPrompt, maxTokens, nil, false)
			if retryErr != nil {
				emitProgress(step, "retry", "planner response parse failed; retrying", "", "")
				plannerFeedback = "Your previous response could not be parsed. Return strict planner JSON only."
				noProgressSteps++
				if noProgressSteps >= noProgressLimit {
					break
				}
				ensureRetryBudget(step)
				continue
			}
			plan, err = decodeMCPToolPlannerResponse(retryText)
			if err != nil {
				s.logDebug(
					"tui mcp planner parse fallback failed",
					"session_id", strings.TrimSpace(req.SessionID),
					"planner_step", step,
					"duration_ms", time.Since(plannerStart).Milliseconds(),
				)
				emitProgress(step, "retry", "planner returned invalid JSON; retrying", "", "")
				plannerFeedback = "Your previous response was invalid planner JSON. Return strict planner JSON only."
				noProgressSteps++
				if noProgressSteps >= noProgressLimit {
					break
				}
				ensureRetryBudget(step)
				continue
			}
		}
		stepHint := plan.StepBudgetHint
		if plan.Step.Total > 0 {
			stepHint = &plan.Step.Total
		}
		stepBudget = plannerStepBudgetFromHint(stepBudget, hardStepCap, step, stepHint)
		if plan.Action == "final" {
			final := strings.TrimSpace(plan.Response)
			if final != "" {
				if plannerFinalResponseNeedsRetry(final) {
					emitProgress(step, "retry", "planner returned a placeholder final; retrying", "", "")
					plannerFeedback = "Your previous final response was rejected because it was a placeholder/progress note. Return the complete final answer now."
					noProgressSteps++
					if noProgressSteps >= noProgressLimit {
						break
					}
					ensureRetryBudget(step)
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
		stepNeedsRetry := false
		for _, call := range plan.ToolCalls {
			if callsExecuted >= toolCallLimit {
				break
			}
			expandedCalls, expandErr := expandPlannerToolCall(call, history)
			if errors.Is(expandErr, errPlannerRepoOverviewNeedsRepoList) {
				recoveryArgs := map[string]any{
					"limit": 200,
				}
				recoveryGraphRef := strings.TrimSpace(mcpToolArgString(call.Arguments, "graph_ref"))
				if recoveryGraphRef != "" {
					recoveryArgs["graph_ref"] = recoveryGraphRef
				}
				recoveryCall := mcpToolCallPlan{
					InstanceID: call.InstanceID,
					ToolName:   "hylla.artifact.list",
					Arguments:  recoveryArgs,
				}
				recoveryInstanceID := strings.TrimSpace(recoveryCall.InstanceID)
				if recoveryInstanceID == "" {
					recoveryInstanceID = "selected-server"
				}
				emitProgress(
					step,
					"tool_call_start",
					fmt.Sprintf("running %s.hylla.artifact.list (auto-recovery)", recoveryInstanceID),
					recoveryInstanceID,
					"hylla.artifact.list",
				)
				recoveryOutput, recoveryErr := s.executeMCPToolCall(ctx, sessions, recoveryCall)
				recoveryRecord := mcpToolExecutionRecord{
					Step:      step,
					Instance:  strings.TrimSpace(recoveryCall.InstanceID),
					ToolName:  "hylla.artifact.list",
					Arguments: cloneMCPArguments(recoveryArgs),
					Output:    truncateMCPToolOutput(recoveryOutput, tuiMCPChatToolOutputLimit),
				}
				if recoveryErr != nil {
					recoveryRecord.Error = recoveryErr.Error()
					appendMCPHistoryRecord(&history, recoveryRecord)
					emitProgress(
						step,
						"tool_call_error",
						fmt.Sprintf("%s.hylla.artifact.list failed (%s)", recoveryInstanceID, recoveryErr.Error()),
						recoveryInstanceID,
						"hylla.artifact.list",
					)
					plannerFeedback = fmt.Sprintf(
						"Invalid tool call: %v. Automatic hylla.artifact.list recovery failed: %v. Return corrected planner JSON.",
						expandErr,
						recoveryErr,
					)
					stepNeedsRetry = true
					break
				}
				appendMCPHistoryRecord(&history, recoveryRecord)
				emitProgress(
					step,
					"tool_call_done",
					fmt.Sprintf("completed %s.hylla.artifact.list (auto-recovery)", recoveryInstanceID),
					recoveryInstanceID,
					"hylla.artifact.list",
				)
				recoverySignature := plannerToolCallSignature(recoveryCall)
				if _, exists := seenCallSignatures[recoverySignature]; !exists {
					seenCallSignatures[recoverySignature] = struct{}{}
					stepIntroducedNewCall = true
				}
				expandedCalls, expandErr = expandPlannerToolCall(call, history)
			}
			if expandErr != nil {
				emitProgress(step, "tool_call_error", expandErr.Error(), strings.TrimSpace(call.InstanceID), strings.TrimSpace(call.ToolName))
				plannerFeedback = fmt.Sprintf("Invalid tool call: %v. Return corrected planner JSON.", expandErr)
				stepNeedsRetry = true
				break
			}
			for _, expandedCall := range expandedCalls {
				if callsExecuted >= toolCallLimit {
					break
				}
				instanceID := strings.TrimSpace(expandedCall.InstanceID)
				toolName := strings.TrimSpace(expandedCall.ToolName)
				if instanceID == "" {
					instanceID = "selected-server"
				}
				emitProgress(step, "tool_call_start", fmt.Sprintf("running %s.%s", instanceID, toolName), instanceID, toolName)
				output, callErr := s.executeMCPToolCall(ctx, sessions, expandedCall)
				record := mcpToolExecutionRecord{
					Step:      step,
					Instance:  strings.TrimSpace(expandedCall.InstanceID),
					ToolName:  strings.TrimSpace(expandedCall.ToolName),
					Arguments: cloneMCPArguments(expandedCall.Arguments),
					Output:    truncateMCPToolOutput(output, tuiMCPChatToolOutputLimit),
				}
				if callErr != nil {
					record.Error = callErr.Error()
					emitProgress(step, "tool_call_error", fmt.Sprintf("%s.%s failed (%s)", instanceID, toolName, callErr.Error()), instanceID, toolName)
				} else {
					emitProgress(step, "tool_call_done", fmt.Sprintf("completed %s.%s", instanceID, toolName), instanceID, toolName)
				}
				signature := plannerToolCallSignature(expandedCall)
				if _, exists := seenCallSignatures[signature]; !exists {
					seenCallSignatures[signature] = struct{}{}
					stepIntroducedNewCall = true
				}
				history = append(history, record)
				callsExecuted++
			}
		}
		if stepNeedsRetry {
			noProgressSteps++
			if noProgressSteps >= noProgressLimit {
				break
			}
			ensureRetryBudget(step)
			continue
		}
		if callsExecuted == 0 {
			fallback := strings.TrimSpace(plan.Response)
			if fallback != "" {
				if plannerFinalResponseNeedsRetry(fallback) {
					emitProgress(step, "retry", "placeholder response rejected; retrying", "", "")
					plannerFeedback = "Your previous response was rejected because it was a placeholder/progress note. Return the complete final answer now."
					noProgressSteps++
					if noProgressSteps >= noProgressLimit {
						break
					}
					ensureRetryBudget(step)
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
			if strings.TrimSpace(plannerFeedback) == "" {
				plannerFeedback = "No tool calls or final answer were returned. Either call tools now or return the complete final answer."
			}
			noProgressSteps++
			if noProgressSteps >= noProgressLimit {
				break
			}
			ensureRetryBudget(step)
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

// resolvePlannerFinalAnswer returns the accepted planner final answer directly.
//
// When streaming is enabled, the planner final is streamed as-is to preserve
// the accepted final text and avoid a second synthesis completion that can
// contaminate user-visible output.
func (s *tuiService) resolvePlannerFinalAnswer(
	_ context.Context,
	req tui.MCPChatRequest,
	_ []mcpToolCatalogEntry,
	_ []mcpToolExecutionRecord,
	_ string,
	_ string,
	final string,
) (string, error) {
	final = strings.TrimSpace(final)
	if final == "" {
		return "", fmt.Errorf("planner final response is empty")
	}
	emitMCPChatFinalStream(req, final)
	return final, nil
}

// appendMCPHistoryRecord appends one tool execution record when history storage is available.
func appendMCPHistoryRecord(history *[]mcpToolExecutionRecord, record mcpToolExecutionRecord) {
	if history == nil {
		return
	}
	*history = append(*history, record)
}

// decodeRepoListRowsFromToolResult extracts artifact rows from hylla.artifact.list tool output.
func decodeRepoListRowsFromToolResult(result *mcp.CallToolResult, fallbackGraphRef string, instanceID string) []mcpRepoListRow {
	type repoRow struct {
		GraphRef    string `json:"graph_ref"`
		ArtifactRef string `json:"artifact_ref"`
		Source      string `json:"source"`
	}
	type payload struct {
		GraphRef  string    `json:"graph_ref"`
		Artifacts []repoRow `json:"artifacts"`
		Repos     []repoRow `json:"repos"`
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
		items := parsed.Artifacts
		if len(items) == 0 {
			items = parsed.Repos
		}
		rows := make([]mcpRepoListRow, 0, len(items))
		for _, repo := range items {
			repoRef := strings.TrimSpace(repo.ArtifactRef)
			if repoRef == "" {
				continue
			}
			rowGraphRef := strings.TrimSpace(repo.GraphRef)
			if rowGraphRef == "" {
				rowGraphRef = graphRef
			}
			rows = append(rows, mcpRepoListRow{
				InstanceID:  instanceID,
				GraphRef:    rowGraphRef,
				ArtifactRef: repoRef,
				Source:      strings.TrimSpace(repo.Source),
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

// decodeRepoListRowsFromText extracts artifact rows from serialized tool history output.
func decodeRepoListRowsFromText(raw string, fallbackGraphRef string, instanceID string) []mcpRepoListRow {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return nil
	}
	type repoRow struct {
		GraphRef    string `json:"graph_ref"`
		ArtifactRef string `json:"artifact_ref"`
		Source      string `json:"source"`
	}
	type payload struct {
		GraphRef  string    `json:"graph_ref"`
		Artifacts []repoRow `json:"artifacts"`
		Repos     []repoRow `json:"repos"`
	}
	rows := make([]mcpRepoListRow, 0)
	for _, candidate := range plannerJSONCandidates(raw) {
		var parsed payload
		if err := json.Unmarshal([]byte(candidate), &parsed); err != nil {
			continue
		}
		graphRef := strings.TrimSpace(parsed.GraphRef)
		if graphRef == "" || strings.EqualFold(graphRef, "all") {
			graphRef = strings.TrimSpace(fallbackGraphRef)
		}
		items := parsed.Artifacts
		if len(items) == 0 {
			items = parsed.Repos
		}
		for _, repo := range items {
			repoRef := strings.TrimSpace(repo.ArtifactRef)
			if repoRef == "" {
				continue
			}
			rowGraphRef := strings.TrimSpace(repo.GraphRef)
			if rowGraphRef == "" || strings.EqualFold(rowGraphRef, "all") {
				rowGraphRef = graphRef
			}
			rows = append(rows, mcpRepoListRow{
				InstanceID:  instanceID,
				GraphRef:    rowGraphRef,
				ArtifactRef: repoRef,
				Source:      strings.TrimSpace(repo.Source),
			})
		}
	}
	return rows
}

// repoRefsFromToolHistory returns deduped repo refs from prior hylla.artifact.list records.
func repoRefsFromToolHistory(history []mcpToolExecutionRecord, instanceID string, graphRef string) []string {
	graphRef = strings.TrimSpace(graphRef)
	repoRefs := make([]string, 0)
	seen := map[string]struct{}{}
	for _, record := range history {
		if strings.TrimSpace(record.ToolName) != "hylla.artifact.list" {
			continue
		}
		if strings.TrimSpace(instanceID) != "" && strings.TrimSpace(record.Instance) != strings.TrimSpace(instanceID) {
			continue
		}
		for _, row := range decodeRepoListRowsFromText(record.Output, graphRef, record.Instance) {
			if row.ArtifactRef == "" {
				continue
			}
			if graphRef != "" && !strings.EqualFold(graphRef, "all") {
				rowGraphRef := strings.TrimSpace(row.GraphRef)
				if rowGraphRef != "" && !strings.EqualFold(rowGraphRef, graphRef) {
					continue
				}
			}
			key := strings.TrimSpace(row.ArtifactRef)
			if key == "" {
				continue
			}
			if _, exists := seen[key]; exists {
				continue
			}
			seen[key] = struct{}{}
			repoRefs = append(repoRefs, key)
		}
	}
	sort.Strings(repoRefs)
	return repoRefs
}

// expandPlannerToolCall rewrites dependent planner calls into safe executable call sets.
func expandPlannerToolCall(call mcpToolCallPlan, history []mcpToolExecutionRecord) ([]mcpToolCallPlan, error) {
	toolName := strings.TrimSpace(call.ToolName)
	if toolName != "hylla.artifact.overview" {
		return []mcpToolCallPlan{call}, nil
	}
	args := cloneMCPArguments(call.Arguments)
	repoRef := strings.TrimSpace(mcpToolArgString(args, "artifact_ref"))
	graphRef := strings.TrimSpace(mcpToolArgString(args, "graph_ref"))
	if repoRef != "" && !strings.EqualFold(repoRef, "all") {
		return []mcpToolCallPlan{call}, nil
	}
	repoRefs := repoRefsFromToolHistory(history, call.InstanceID, graphRef)
	if len(repoRefs) == 0 {
		return nil, errPlannerRepoOverviewNeedsRepoList
	}
	expanded := make([]mcpToolCallPlan, 0, len(repoRefs))
	for _, discoveredRepo := range repoRefs {
		nextArgs := cloneMCPArguments(args)
		nextArgs["artifact_ref"] = discoveredRepo
		expanded = append(expanded, mcpToolCallPlan{
			InstanceID: call.InstanceID,
			ToolName:   call.ToolName,
			Arguments:  nextArgs,
		})
	}
	return expanded, nil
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

// plannerCompletionTokenLimit clamps planner completion token budgets for latency and cost control.
func plannerCompletionTokenLimit(requested int) int {
	switch {
	case requested <= 0:
		defaultTokens := tuiMCPChatPlannerDefaultOutputTokens
		if defaultTokens > tuiMCPChatPlannerCompletionTokenCap {
			return tuiMCPChatPlannerCompletionTokenCap
		}
		return defaultTokens
	case requested > tuiMCPChatPlannerCompletionTokenCap:
		return tuiMCPChatPlannerCompletionTokenCap
	default:
		return requested
	}
}

// plannerFinalSynthesisTokenLimit clamps final synthesis token budgets for latency and cost control.
func plannerFinalSynthesisTokenLimit(requested int) int {
	switch {
	case requested <= 0:
		return tuiMCPChatFinalSynthesisTokenCap
	case requested > tuiMCPChatFinalSynthesisTokenCap:
		return tuiMCPChatFinalSynthesisTokenCap
	default:
		return requested
	}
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
	maxTokens := plannerFinalSynthesisTokenLimit(req.MaxTokens)
	prompt := buildMCPFinalSynthesisPrompt(catalog, history, conversation, reason)
	allowStreaming := req.Stream != nil
	synthesisStart := time.Now()
	response, err := s.runPlannerCompletion(ctx, req, prompt, maxTokens, nil, allowStreaming)
	s.logDebug(
		"tui mcp final synthesis completion",
		"session_id", strings.TrimSpace(req.SessionID),
		"duration_ms", time.Since(synthesisStart).Milliseconds(),
		"max_tokens", maxTokens,
		"has_error", err != nil,
	)
	if err != nil {
		fallback := plannerLoopFallbackResponse(history, err)
		emitMCPChatFinalStream(req, fallback)
		return fallback, nil
	}
	final := extractPlannerFinalText(response)
	if allowStreaming {
		final = strings.TrimSpace(final)
		if final == "" || plannerFinalResponseNeedsRetry(final) {
			fallback := plannerLoopFallbackResponse(history, nil)
			emitMCPChatFinalStream(req, fallback)
			return fallback, nil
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
			fallback := plannerLoopFallbackResponse(history, fmt.Errorf("final synthesis retry failed: %w", retryErr))
			return fallback, nil
		}
		final = extractPlannerFinalText(retryText)
	}
	final = strings.TrimSpace(final)
	if final == "" || plannerFinalResponseNeedsRetry(final) {
		return plannerLoopFallbackResponse(history, nil), nil
	}
	return final, nil
}

// plannerLoopFallbackResponse returns a deterministic non-placeholder final response when synthesis fails.
func plannerLoopFallbackResponse(history []mcpToolExecutionRecord, synthErr error) string {
	repoRefs := repoRefsFromToolHistory(history, "", "")
	toolErrs := make([]string, 0, 3)
	seen := map[string]struct{}{}
	for i := len(history) - 1; i >= 0 && len(toolErrs) < 3; i-- {
		value := strings.TrimSpace(history[i].Error)
		if value == "" {
			continue
		}
		if _, ok := seen[value]; ok {
			continue
		}
		seen[value] = struct{}{}
		toolErrs = append(toolErrs, value)
	}
	lines := []string{
		"I couldn't complete this graph chat turn with a grounded final answer.",
	}
	if len(repoRefs) > 0 {
		lines = append(lines, fmt.Sprintf("Observed repo refs: %s.", strings.Join(repoRefs, ", ")))
	} else {
		lines = append(lines, "No usable MCP tool results were produced in this turn.")
	}
	if len(toolErrs) > 0 {
		lines = append(lines, fmt.Sprintf("Recent tool errors: %s.", strings.Join(toolErrs, " | ")))
	}
	if synthErr != nil {
		lines = append(lines, fmt.Sprintf("Final synthesis error: %s.", strings.TrimSpace(synthErr.Error())))
	}
	lines = append(lines, "Retry the request, or list repos first and then request repo details.")
	return strings.Join(lines, "\n")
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

// emitMCPChatFinalStream emits planner-final answer text to the stream callback.
func emitMCPChatFinalStream(req tui.MCPChatRequest, final string) {
	if req.Stream == nil {
		return
	}
	final = strings.TrimSpace(final)
	if final == "" {
		return
	}
	defer func() {
		_ = recover()
	}()
	req.Stream(final)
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
			"step": map[string]any{
				"type": "object",
				"properties": map[string]any{
					"index": map[string]any{
						"type":        "integer",
						"minimum":     1,
						"description": "Current planner step index (1-based).",
					},
					"total": map[string]any{
						"type":        "integer",
						"minimum":     1,
						"maximum":     tuiMCPChatPlannerAbsoluteStepCap,
						"description": "Estimated total planner steps for this turn.",
					},
					"title": map[string]any{
						"type":        "string",
						"description": "Short step label shown to the user.",
					},
					"done": map[string]any{
						"type":        "boolean",
						"description": "True when the planner has completed this step.",
					},
				},
				"required":             []string{"index", "total", "title", "done"},
				"additionalProperties": false,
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
		Required: []string{"action", "response", "tool_calls", "step"},
		Strict:   true,
	}
}

// openMCPToolSessions connects to selected servers and discovers available MCP tools.
func (s *tuiService) openMCPToolSessions(ctx context.Context, instanceIDs []string) (map[string]*mcpToolSession, error) {
	if ctx == nil {
		ctx = context.Background()
	}
	if _, hasDeadline := ctx.Deadline(); !hasDeadline {
		openCtx, cancel := context.WithTimeout(ctx, tuiMCPToolSessionOpenTimeout)
		defer cancel()
		ctx = openCtx
	}
	sessions := make(map[string]*mcpToolSession, len(instanceIDs))
	for _, instanceID := range instanceIDs {
		instance := s.findMCPInstance(instanceID)
		if instance == nil || instance.isStopped() {
			closeMCPToolSessions(sessions)
			return nil, fmt.Errorf("selected MCP server %q is not running", instanceID)
		}
		session, err := s.openMCPToolSessionWithRetry(ctx, instance)
		if err != nil {
			closeMCPToolSessions(sessions)
			return nil, err
		}
		graphRefs := normalizedGraphRefs(instance.Options.GraphRefs, s.runner.config.MCP.DefaultGraph)
		session.GraphRefs = append([]string{}, graphRefs...)
		sessions[instanceID] = session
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

// openMCPToolSessionWithRetry opens one MCP tool session with bounded retry/backoff.
func (s *tuiService) openMCPToolSessionWithRetry(ctx context.Context, instance *mcpInstance) (*mcpToolSession, error) {
	if instance == nil {
		return nil, fmt.Errorf("mcp instance is nil")
	}
	backoff := tuiMCPToolSessionRetryInitialBackoff
	attempts := 0
	var lastErr error
	for {
		attempts++
		session, err := s.openMCPToolSessionOnce(ctx, instance)
		if err == nil {
			if attempts > 1 {
				s.logInfo("tui mcp tool session opened after retry", "instance_id", instance.ID, "attempts", attempts)
			}
			return session, nil
		}
		lastErr = err
		timer := time.NewTimer(backoff)
		select {
		case <-ctx.Done():
			timer.Stop()
			return nil, fmt.Errorf("open MCP session for %q failed after %d attempts: %w (last error: %v)", strings.TrimSpace(instance.ID), attempts, ctx.Err(), lastErr)
		case <-timer.C:
		}
		if backoff < tuiMCPToolSessionRetryMaxBackoff {
			backoff *= 2
			if backoff > tuiMCPToolSessionRetryMaxBackoff {
				backoff = tuiMCPToolSessionRetryMaxBackoff
			}
		}
	}
}

// openMCPToolSessionOnce opens one MCP tool session and lists available tools.
func (s *tuiService) openMCPToolSessionOnce(ctx context.Context, instance *mcpInstance) (*mcpToolSession, error) {
	if instance == nil {
		return nil, fmt.Errorf("mcp instance is nil")
	}
	instanceID := strings.TrimSpace(instance.ID)
	baseURL := mcpBaseURL(instance.ListenAddr, instance.Endpoint)
	client, err := newMCPToolClient(baseURL)
	if err != nil {
		return nil, fmt.Errorf("connect to MCP server %q at %s: %w", instanceID, baseURL, err)
	}
	if err := initializeMCPClient(ctx, client); err != nil {
		_ = client.Close()
		return nil, fmt.Errorf("initialize MCP server %q: %w", instanceID, err)
	}
	toolResult, err := client.ListTools(ctx, mcp.ListToolsRequest{})
	if err != nil {
		_ = client.Close()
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
	return &mcpToolSession{
		InstanceID: instanceID,
		ListenAddr: instance.ListenAddr,
		Endpoint:   instance.Endpoint,
		Client:     client,
		Tools:      tools,
	}, nil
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
		"tool_execution_history contains evidence collected in this turn only.",
		"If required evidence is missing, call tools directly; do not ask the user for permission.",
		"If the user asks what tools are available, answer directly from available_tools.",
		"If the user asks what graphs are configured, call hylla.graph.list unless tool_execution_history already has current graph.list output.",
		"If the user asks to list repos in the graph/DB, call hylla.artifact.list (not hylla.search with wildcard queries).",
		"If the user asks what those repos do, call hylla.artifact.overview for each artifact_ref returned by hylla.artifact.list.",
		"Never call hylla.artifact.overview without artifact_ref.",
		"If the user asks for all repos, use artifact_ref=\"all\" only after hylla.artifact.list has provided repo refs.",
		"Do not ask the user for artifact_ref when hylla.artifact.list can discover repos.",
		"For every graph-scoped tool call, set arguments.graph_ref explicitly.",
		"Use arguments.graph_ref=\"all\" when the request requires selected-graph fanout.",
		"When the user asks what repos/codebases do, answer with short purpose statements, not raw metadata dumps.",
		"When the user does not ask for raw metadata, summarize meaning instead of dumping timestamps/IDs/config fields.",
		"Do not repeat the same tool call with identical arguments if it already ran in tool_execution_history.",
		"If enough evidence exists to answer, return action=\"final\" immediately.",
		"Avoid exploratory loops: call only the minimum tools needed to answer this turn.",
		"Do not claim that tool history is unavailable when tool_execution_history is non-empty.",
		"Do not return placeholder/progress text such as \"I'll return...\", \"Returning...\", or \"Preparing to...\".",
		"Do not return self-instructions like \"Use existing ... to produce a final answer\".",
		"When action is \"final\", response must be the complete answer for the user in this turn.",
		"Return strict JSON only. Do not include markdown, prose wrappers, or code fences.",
		"Always populate step.index, step.total, step.title, and step.done.",
		"When action is \"final\", step.done must be true.",
		"When action is \"tool_calls\", step.done must be false.",
		"Provide step_budget_hint as your total planner-step estimate (1-40) for this turn.",
		"When finalizing now, set step_budget_hint to the current step number.",
		"Return ONLY valid JSON in this exact shape:",
		`{"action":"tool_calls|final","response":"string","tool_calls":[{"instance_id":"string","tool_name":"string","arguments":{"graph_ref":"string|all"}}],"step":{"index":1,"total":1,"title":"string","done":false},"step_budget_hint":1}`,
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
		"tool_execution_history contains evidence collected in this turn only.",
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
		"using existing tool outputs",
		"list repos in graph and short purpose statements",
		"no additional tool calls are needed",
		"no further mcp tool calls needed",
		"use existing hylla.graph.list output",
		"use existing hylla.artifact.list output",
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
		return mcpToolPlannerResponse{}, fmt.Errorf("planner response did not contain JSON")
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
	plan.Step.Title = strings.TrimSpace(plan.Step.Title)
	for idx := range plan.ToolCalls {
		plan.ToolCalls[idx].InstanceID = strings.TrimSpace(plan.ToolCalls[idx].InstanceID)
		plan.ToolCalls[idx].ToolName = strings.TrimSpace(plan.ToolCalls[idx].ToolName)
		if plan.ToolCalls[idx].Arguments == nil {
			plan.ToolCalls[idx].Arguments = map[string]any{}
		}
	}
	if plan.Step.Index <= 0 {
		return mcpToolPlannerResponse{}, fmt.Errorf("planner step.index must be >= 1")
	}
	if plan.Step.Total <= 0 {
		return mcpToolPlannerResponse{}, fmt.Errorf("planner step.total must be >= 1")
	}
	if plan.Step.Total > tuiMCPChatPlannerAbsoluteStepCap {
		return mcpToolPlannerResponse{}, fmt.Errorf("planner step.total exceeds max %d", tuiMCPChatPlannerAbsoluteStepCap)
	}
	if plan.Step.Index > plan.Step.Total {
		return mcpToolPlannerResponse{}, fmt.Errorf("planner step.index exceeds step.total")
	}
	if plan.Step.Title == "" {
		return mcpToolPlannerResponse{}, fmt.Errorf("planner step.title is empty")
	}
	switch plan.Action {
	case "tool_calls":
		if len(plan.ToolCalls) == 0 {
			return mcpToolPlannerResponse{}, fmt.Errorf("planner action tool_calls requires at least one tool call")
		}
		if plan.Response != "" {
			return mcpToolPlannerResponse{}, fmt.Errorf("planner action tool_calls requires empty response")
		}
		if plan.Step.Done {
			return mcpToolPlannerResponse{}, fmt.Errorf("planner action tool_calls requires step.done=false")
		}
	case "final":
		if plan.Response == "" {
			return mcpToolPlannerResponse{}, fmt.Errorf("planner action final requires non-empty response")
		}
		if len(plan.ToolCalls) > 0 {
			return mcpToolPlannerResponse{}, fmt.Errorf("planner action final requires empty tool_calls")
		}
		if !plan.Step.Done {
			return mcpToolPlannerResponse{}, fmt.Errorf("planner action final requires step.done=true")
		}
	case "":
		return mcpToolPlannerResponse{}, fmt.Errorf("planner action is empty")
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
	if mcpToolRequiresGraphRef(toolName) {
		args = ensureToolCallGraphRef(args, session.GraphRefs)
		graphRef := strings.TrimSpace(mcpToolArgString(args, "graph_ref"))
		if strings.EqualFold(graphRef, "all") {
			return executeMCPToolCallAcrossGraphs(ctx, session, toolName, args)
		}
		if graphRef == "" {
			return "", fmt.Errorf("graph_ref is required for %s", toolName)
		}
	}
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

// mcpToolRequiresGraphRef reports whether a tool should always receive explicit graph_ref/all scoping.
func mcpToolRequiresGraphRef(toolName string) bool {
	switch strings.TrimSpace(toolName) {
	case "hylla.graph.list", "hylla.config.refresh", "hylla.task.get":
		return false
	default:
		return strings.HasPrefix(strings.TrimSpace(toolName), "hylla.")
	}
}

// ensureToolCallGraphRef injects graph_ref/all for graph-scoped tool calls when missing.
func ensureToolCallGraphRef(args map[string]any, graphRefs []string) map[string]any {
	if args == nil {
		args = map[string]any{}
	}
	graphRef := strings.TrimSpace(mcpToolArgString(args, "graph_ref"))
	if graphRef != "" {
		return args
	}
	graphRefs = dedupeStringList(graphRefs)
	if len(graphRefs) == 1 {
		args["graph_ref"] = graphRefs[0]
		return args
	}
	args["graph_ref"] = "all"
	return args
}

// executeMCPToolCallAcrossGraphs fans a graph-scoped tool call across selected graphs and aggregates output.
func executeMCPToolCallAcrossGraphs(
	ctx context.Context,
	session *mcpToolSession,
	toolName string,
	args map[string]any,
) (string, error) {
	if session == nil || session.Client == nil {
		return "", fmt.Errorf("mcp session is not initialized")
	}
	graphRefs := dedupeStringList(session.GraphRefs)
	if len(graphRefs) == 0 {
		discovered, err := discoverSessionGraphRefs(ctx, session)
		if err != nil {
			return "", err
		}
		graphRefs = dedupeStringList(discovered)
		if len(graphRefs) == 0 {
			return "", fmt.Errorf("graph_ref=\"all\" requires selected graph refs for %s", toolName)
		}
	}

	type perGraphSummary struct {
		GraphRef string `json:"graph_ref"`
		Count    int    `json:"count,omitempty"`
		Error    string `json:"error,omitempty"`
	}

	perGraph := make([]perGraphSummary, 0, len(graphRefs))
	var callErrs []string

	if toolName == "hylla.artifact.list" {
		allRows := make([]mcpRepoListRow, 0)
		totalRaw := 0
		for _, graphRef := range graphRefs {
			callArgs := cloneMCPArguments(args)
			callArgs["graph_ref"] = graphRef
			callReq := mcp.CallToolRequest{
				Params: mcp.CallToolParams{
					Name:      toolName,
					Arguments: callArgs,
				},
			}
			result, err := session.Client.CallTool(ctx, callReq)
			rows := decodeRepoListRowsFromToolResult(result, graphRef, session.InstanceID)
			totalRaw += len(rows)
			summary := perGraphSummary{
				GraphRef: graphRef,
				Count:    len(rows),
			}
			if err != nil {
				summary.Error = err.Error()
				callErrs = append(callErrs, fmt.Sprintf("%s: %v", graphRef, err))
			} else if result != nil && result.IsError {
				summary.Error = fmt.Sprintf("tool %s on %s returned an error", toolName, session.InstanceID)
				callErrs = append(callErrs, fmt.Sprintf("%s: %s", graphRef, summary.Error))
			} else {
				allRows = append(allRows, rows...)
			}
			perGraph = append(perGraph, summary)
		}

		deduped := make([]mcpRepoListRow, 0, len(allRows))
		seen := map[string]struct{}{}
		for _, row := range allRows {
			key := strings.TrimSpace(row.ArtifactRef)
			if key == "" {
				continue
			}
			if _, exists := seen[key]; exists {
				continue
			}
			seen[key] = struct{}{}
			deduped = append(deduped, row)
		}
		sort.Slice(deduped, func(i, j int) bool {
			if deduped[i].GraphRef != deduped[j].GraphRef {
				return deduped[i].GraphRef < deduped[j].GraphRef
			}
			return deduped[i].ArtifactRef < deduped[j].ArtifactRef
		})

		type repoRow struct {
			GraphRef    string `json:"graph_ref"`
			ArtifactRef string `json:"artifact_ref"`
			Source      string `json:"source,omitempty"`
		}
		repos := make([]repoRow, 0, len(deduped))
		for _, row := range deduped {
			repos = append(repos, repoRow{
				GraphRef:    strings.TrimSpace(row.GraphRef),
				ArtifactRef: strings.TrimSpace(row.ArtifactRef),
				Source:      strings.TrimSpace(row.Source),
			})
		}
		payload := map[string]any{
			"graph_ref":             "all",
			"graph_count":           len(graphRefs),
			"graph_refs":            graphRefs,
			"result_count_total":    totalRaw,
			"result_count_returned": len(repos),
			"deduped_count":         totalRaw - len(repos),
			"count":                 len(repos),
			"repos":                 repos,
			"per_graph":             perGraph,
		}
		raw, _ := json.Marshal(payload)
		if len(callErrs) > 0 {
			return string(raw), fmt.Errorf("graph fanout errors: %s", strings.Join(callErrs, "; "))
		}
		return string(raw), nil
	}

	type genericGraphResult struct {
		GraphRef string `json:"graph_ref"`
		Output   string `json:"output,omitempty"`
		Error    string `json:"error,omitempty"`
	}
	results := make([]genericGraphResult, 0, len(graphRefs))
	for _, graphRef := range graphRefs {
		callArgs := cloneMCPArguments(args)
		callArgs["graph_ref"] = graphRef
		callReq := mcp.CallToolRequest{
			Params: mcp.CallToolParams{
				Name:      toolName,
				Arguments: callArgs,
			},
		}
		result, err := session.Client.CallTool(ctx, callReq)
		rendered := flattenMCPToolResult(result)
		entry := genericGraphResult{
			GraphRef: graphRef,
			Output:   rendered,
		}
		if err != nil {
			entry.Error = err.Error()
			callErrs = append(callErrs, fmt.Sprintf("%s: %v", graphRef, err))
		} else if result != nil && result.IsError {
			entry.Error = fmt.Sprintf("tool %s on %s returned an error", toolName, session.InstanceID)
			callErrs = append(callErrs, fmt.Sprintf("%s: %s", graphRef, entry.Error))
		}
		results = append(results, entry)
	}
	payload := map[string]any{
		"graph_ref":             "all",
		"graph_count":           len(graphRefs),
		"graph_refs":            graphRefs,
		"result_count_total":    len(results),
		"result_count_returned": len(results),
		"deduped_count":         0,
		"results":               results,
	}
	raw, _ := json.Marshal(payload)
	if len(callErrs) > 0 {
		return string(raw), fmt.Errorf("graph fanout errors: %s", strings.Join(callErrs, "; "))
	}
	return string(raw), nil
}

// discoverSessionGraphRefs discovers graph names for fanout calls via hylla.graph.list when available.
func discoverSessionGraphRefs(ctx context.Context, session *mcpToolSession) ([]string, error) {
	if session == nil || session.Client == nil {
		return nil, fmt.Errorf("mcp session is not initialized")
	}
	if _, ok := session.Tools["hylla.graph.list"]; !ok {
		return nil, nil
	}
	result, err := session.Client.CallTool(ctx, mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Name:      "hylla.graph.list",
			Arguments: map[string]any{},
		},
	})
	if err != nil {
		return nil, fmt.Errorf("discover graph refs with hylla.graph.list: %w", err)
	}
	type graph struct {
		Name string `json:"name"`
	}
	type payload struct {
		Graphs []graph `json:"graphs"`
	}
	refs := make([]string, 0)
	appendFromRaw := func(raw []byte) {
		var parsed payload
		if len(raw) == 0 {
			return
		}
		if err := json.Unmarshal(raw, &parsed); err != nil {
			return
		}
		for _, graph := range parsed.Graphs {
			name := strings.TrimSpace(graph.Name)
			if name == "" {
				continue
			}
			refs = append(refs, name)
		}
	}
	if result != nil {
		for _, content := range result.Content {
			text := strings.TrimSpace(mcp.GetTextFromContent(content))
			if text == "" {
				continue
			}
			appendFromRaw([]byte(text))
		}
		if len(refs) == 0 && result.StructuredContent != nil {
			raw, marshalErr := json.Marshal(result.StructuredContent)
			if marshalErr == nil {
				appendFromRaw(raw)
			}
		}
	}
	return dedupeStringList(refs), nil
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
	GraphRef    string
	ArtifactRef string
	NodeID      string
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
						"artifact_ref": target.ArtifactRef,
						"node_id":      target.NodeID,
						"limit":        tuiMCPChatNodeFullLimit,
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
						"graph_ref":    fallbackText(target.GraphRef, graphLabel),
						"artifact_ref": target.ArtifactRef,
						"node_id":      target.NodeID,
					}, nodeRendered))
					if _, exists := seenRepoRefs[target.ArtifactRef]; !exists && len(collectedRepoRefs) < tuiMCPChatRepoOverviewTargets {
						seenRepoRefs[target.ArtifactRef] = struct{}{}
						collectedRepoRefs = append(collectedRepoRefs, target.ArtifactRef)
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
						"artifact_ref":    repoRef,
						"limit":           tuiMCPChatRepoOverviewLimit,
						"include_summary": true,
					}
					if graphArg != "" {
						overviewArgs["graph_ref"] = graphArg
					}
					_, overviewRendered, err := s.callMCPTool(ctx, client, instanceID, "hylla.artifact.overview", overviewArgs)
					if err != nil {
						s.logWarn(
							"tui mcp chat optional tool call failed",
							"instance_id", instanceID,
							"tool", "hylla.artifact.overview",
							"artifact_ref", repoRef,
							"err", err,
						)
						continue
					}
					perGraphSections = append(perGraphSections, formatMCPToolSection("hylla.artifact.overview", map[string]string{
						"graph_ref":    graphLabel,
						"artifact_ref": repoRef,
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

// truncateMCPToolOutput limits tool payload size by token budget for prompt stability.
func truncateMCPToolOutput(text string, maxTokens int) string {
	return truncateTextToTokenBudget(text, maxTokens)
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
		repoRef := strings.TrimSpace(hit.ArtifactRef)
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
			GraphRef:    graphRef,
			ArtifactRef: repoRef,
			NodeID:      nodeID,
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
		repoRef := strings.TrimSpace(hit.ArtifactRef)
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
		ID          string `json:"id"`
		ArtifactRef string `json:"artifact_ref"`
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
				GraphRef:    strings.TrimSpace(payload.GraphRef),
				ArtifactRef: strings.TrimSpace(item.ArtifactRef),
				NodeID:      strings.TrimSpace(item.ID),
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
func initializeMCPClient(ctx context.Context, client mcpInitClient) error {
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

// waitForMCPServerReady polls a freshly started MCP server until initialize/tools/list succeeds.
func waitForMCPServerReady(ctx context.Context, instanceID string, baseURL string, errCh <-chan error) error {
	if ctx == nil {
		ctx = context.Background()
	}
	if _, hasDeadline := ctx.Deadline(); !hasDeadline {
		waitCtx, cancel := context.WithTimeout(ctx, tuiMCPStartTimeout)
		defer cancel()
		ctx = waitCtx
	}
	attempts := 0
	backoff := tuiMCPReadyProbeInitialBackoff
	var lastErr error
	for {
		attempts++
		attemptCtx, cancel := context.WithTimeout(ctx, tuiMCPReadyProbeAttemptTimeout)
		lastErr = probeMCPServerTools(attemptCtx, baseURL)
		cancel()
		if lastErr == nil {
			return nil
		}
		select {
		case serveErr := <-errCh:
			if serveErr == nil {
				return fmt.Errorf("mcp server %q stopped before readiness probe succeeded", instanceID)
			}
			return fmt.Errorf("mcp server %q exited before readiness probe succeeded: %w", instanceID, serveErr)
		default:
		}
		timer := time.NewTimer(backoff)
		select {
		case <-ctx.Done():
			timer.Stop()
			return fmt.Errorf("mcp server %q readiness timed out after %d attempts: %w (last error: %v)", instanceID, attempts, ctx.Err(), lastErr)
		case <-timer.C:
		}
		if backoff < tuiMCPReadyProbeMaxBackoff {
			backoff *= 2
			if backoff > tuiMCPReadyProbeMaxBackoff {
				backoff = tuiMCPReadyProbeMaxBackoff
			}
		}
	}
}

// probeMCPServerTools verifies initialize + tools/list for one MCP server URL.
func probeMCPServerTools(ctx context.Context, baseURL string) error {
	client, err := newMCPToolClient(baseURL)
	if err != nil {
		return err
	}
	defer func() { _ = client.Close() }()
	if err := initializeMCPClient(ctx, client); err != nil {
		return err
	}
	_, err = client.ListTools(ctx, mcp.ListToolsRequest{})
	return err
}

// mcpBaseURL normalizes listen/endpoint values into an MCP base URL.
func mcpBaseURL(listenAddr string, endpoint string) string {
	listenAddr = normalizedMCPListenAddr(listenAddr)
	if strings.HasPrefix(listenAddr, ":") {
		listenAddr = "127.0.0.1" + listenAddr
	}
	if !strings.HasPrefix(listenAddr, "http://") && !strings.HasPrefix(listenAddr, "https://") {
		listenAddr = "http://" + listenAddr
	}
	endpoint = normalizedMCPEndpoint(endpoint)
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
	s.syncRuntimeInspectInstances()
	sessionRuns := s.inspectRunSnapshot()
	instances := make([]tui.InspectInstance, 0, len(sessionRuns))
	for _, instance := range sessionRuns {
		if instance == nil {
			continue
		}
		if row := s.toTUIInspectInstance(instance); row != nil {
			instances = append(instances, *row)
		}
	}
	return instances
}

// StartInspect launches an ingest job with log buffering.
func (s *tuiService) StartInspect(ctx context.Context, plan tui.InspectPlan) (*tui.InspectInstance, error) {
	if s == nil || s.session == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	if ctx == nil {
		ctx = context.Background()
	}
	if len(plan.BatchVersions) > 0 {
		return s.StartInspectBatch(ctx, plan)
	}
	instance, err := s.startInspectRun(ctx, plan, inspectProcessTitle(plan), true, nil)
	if err != nil {
		return nil, err
	}
	return s.toTUIInspectInstance(instance), nil
}

// startInspectRun launches one single-revision ingest job and registers it in the TUI process list.
func (s *tuiService) startInspectRun(ctx context.Context, plan tui.InspectPlan, title string, includeFileLog bool, aggregate io.Writer) (*inspectInstance, error) {
	if s == nil || s.session == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	if ctx == nil {
		ctx = context.Background()
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	s.refreshDgraphOverrides(ctx)
	options := inspectOptionsFromPlan(plan)
	instanceID := s.nextInspectInstanceID()
	logs, log, logCloser, err := s.newInspectProcessLogger(instanceID, aggregate, includeFileLog)
	if err != nil {
		return nil, err
	}
	runner := NewRunner(log, s.runner.storage, s.runner.config, s.runner.schema, s.runner.options)
	if _, err := resolveInspectDgraphTarget(s.runner.config, options); err != nil {
		if logCloser != nil {
			_ = logCloser.Close()
		}
		return nil, mapDgraphUnavailable(err)
	}
	inspectCtx, cancel := context.WithCancel(ctx)
	done := make(chan error, 1)
	instance := &inspectInstance{
		ID:        instanceID,
		Title:     strings.TrimSpace(title),
		StartedAt: time.Now(),
		Logs:      logs,
		Done:      done,
		Cancel:    cancel,
		status:    "running",
	}
	s.appendInspectRun(instance)
	go func() {
		defer func() {
			if logCloser != nil {
				_ = logCloser.Close()
			}
		}()
		resolvedOptions, err := s.resolveInspectRepoSelection(inspectCtx, options)
		if errors.Is(err, context.Canceled) {
			log.Info("ingest run canceled", "run_id", options.RunID)
			instance.setStatus("stopped")
			done <- nil
			return
		}
		if err != nil {
			mappedErr := mapDgraphUnavailable(err)
			log.Error("inspect preflight failed", "run_id", options.RunID, "err", mappedErr)
			instance.setStatus("error")
			done <- mappedErr
			return
		}
		options = resolvedOptions
		s.logInfo("tui inspect start requested", "source_dir", options.SourceDir, "source_url", options.SourceURL, "graph_ref", options.GraphRef, "enrichment_mode", options.EnrichmentMode, "run_id", options.RunID, "branch", options.Branch, "commit", options.Commit, "ref", options.Ref, "version", options.Version)
		err = runner.runInspectWithOptions(inspectCtx, options)
		if errors.Is(err, context.Canceled) {
			log.Info("ingest run canceled", "run_id", options.RunID)
			instance.setStatus("stopped")
			done <- nil
			return
		}
		if err != nil {
			mappedErr := mapDgraphUnavailable(err)
			log.Error("ingest run failed", "run_id", options.RunID, "err", mappedErr)
			instance.setStatus("error")
			done <- mappedErr
			return
		}
		log.Info("ingest run completed", "run_id", options.RunID)
		instance.setStatus("completed")
		done <- nil
	}()
	return instance, nil
}

// StartInspectBatch launches one synthetic batch parent plus one child ingest per selected module version.
func (s *tuiService) StartInspectBatch(ctx context.Context, plan tui.InspectPlan) (*tui.InspectInstance, error) {
	if s == nil || s.session == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	if ctx == nil {
		ctx = context.Background()
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	childPlans, err := expandInspectBatchPlans(plan)
	if err != nil {
		return nil, err
	}
	batchCtx, cancel := context.WithCancel(ctx)
	parentID := s.nextInspectInstanceID()
	logs, batchLog, logCloser, err := s.newInspectProcessLogger(parentID, nil, true)
	if err != nil {
		cancel()
		return nil, err
	}
	parentMirror, parentMirrorCloser, err := CombineInteractiveProcessMirrorOutput(logs, s.runner.config.CLI.LogFile, parentID)
	if err != nil {
		cancel()
		if logCloser != nil {
			_ = logCloser.Close()
		}
		return nil, err
	}
	done := make(chan error, 1)
	parent := &inspectInstance{
		ID:        parentID,
		StartedAt: time.Now(),
		Logs:      logs,
		Done:      done,
		Cancel:    cancel,
		status:    "running",
		batch: &inspectBatchState{
			repoLabel: inspectBatchRepoLabel(plan),
			total:     len(childPlans),
			childIDs:  make([]string, 0, len(childPlans)),
		},
	}
	s.appendInspectRun(parent)
	go func() {
		defer func() {
			if parentMirrorCloser != nil {
				_ = parentMirrorCloser.Close()
			}
			if logCloser != nil {
				_ = logCloser.Close()
			}
		}()
		parentRepoLabel := parent.batch.repoLabel
		parentTotal := parent.batch.total
		concurrency := batchInspectChildConcurrency(parentTotal)
		batchLog.Info("batch ingest started", "repo", parentRepoLabel, "modules", parentTotal)
		type batchChildResult struct {
			childID string
			version string
			repoID  string
			status  string
			err     error
		}
		results := make(chan batchChildResult, len(childPlans))
		started := 0
		active := 0
		launchFailures := 0
		nextPlan := 0
		launchAvailable := func() {
			for active < concurrency && nextPlan < len(childPlans) {
				childPlan := childPlans[nextPlan]
				nextPlan++
				childRepoID := inspectProcessRepoLabel(childPlan)
				if err := batchCtx.Err(); err != nil {
					s.recordBatchChildLaunch(parent, "", childPlan.Version, childRepoID, err, batchLog)
					continue
				}
				child, startErr := startInspectRunForBatch(s, batchCtx, childPlan, inspectProcessTitle(childPlan), true, parentMirror)
				if startErr != nil {
					if !errors.Is(startErr, context.Canceled) && !strings.EqualFold(parent.statusValue(), "stopping") && !strings.EqualFold(parent.statusValue(), "stopped") {
						launchFailures++
					}
					s.recordBatchChildLaunch(parent, "", childPlan.Version, childRepoID, startErr, batchLog)
					continue
				}
				started++
				active++
				s.recordBatchChildLaunch(parent, child.ID, childPlan.Version, childRepoID, nil, batchLog)
				go func(instance *inspectInstance, version string, repoID string) {
					err := <-instance.Done
					results <- batchChildResult{
						childID: strings.TrimSpace(instance.ID),
						version: strings.TrimSpace(version),
						repoID:  strings.TrimSpace(repoID),
						status:  instance.statusValue(),
						err:     err,
					}
				}(child, childPlan.Version, childRepoID)
			}
		}
		launchAvailable()
		parent.mu.RLock()
		stopped := parent.batch.stopped
		running := parent.batch.running
		total := parent.batch.total
		parent.mu.RUnlock()
		batchLog.Info("batch child launch window ready", "started", started, "failed", launchFailures, "stopped", stopped, "running", running, "pending", len(childPlans)-nextPlan, "concurrency", concurrency, "total", total)
		if started == 0 {
			if errors.Is(batchCtx.Err(), context.Canceled) || strings.EqualFold(parent.statusValue(), "stopping") || strings.EqualFold(parent.statusValue(), "stopped") {
				parent.setStatus("stopped")
				batchLog.Info("batch ingest stopped", "finished", 0, "failed", parent.batch.failed, "stopped", parent.batch.stopped, "running", 0, "total", parent.batch.total)
				done <- nil
				return
			}
			parent.setStatus("error")
			err := fmt.Errorf("batch ingest could not start any module runs")
			if launchFailures > 0 {
				err = fmt.Errorf("batch ingest could not start any module runs (%d launch failures)", launchFailures)
			}
			batchLog.Error("batch ingest failed", "repo", parent.batch.repoLabel, "err", err)
			done <- err
			return
		}
		for completed := 0; completed < started || nextPlan < len(childPlans); completed++ {
			if active == 0 && nextPlan >= len(childPlans) {
				break
			}
			result := <-results
			if active > 0 {
				active--
			}
			s.recordBatchChildCompletion(parent, result.childID, result.version, result.repoID, result.status, result.err, batchLog)
			launchAvailable()
		}
		finalErr := s.finishBatchInspect(parent, batchLog, launchFailures)
		done <- finalErr
	}()
	return s.toTUIInspectInstance(parent), nil
}

// batchInspectChildConcurrency returns the active child-ingest limit for one batch parent.
func batchInspectChildConcurrency(total int) int {
	return boundedBatchConcurrency(total)
}

// recordBatchChildLaunch updates batch aggregate counters and writes one launch event.
func (s *tuiService) recordBatchChildLaunch(parent *inspectInstance, childID string, version string, repoID string, err error, log *logger.Logger) {
	if parent == nil || parent.batch == nil || log == nil {
		return
	}
	version = strings.TrimSpace(version)
	childID = strings.TrimSpace(childID)
	repoID = strings.TrimSpace(repoID)
	canceled := err != nil && (errors.Is(err, context.Canceled) || strings.EqualFold(parent.statusValue(), "stopping") || strings.EqualFold(parent.statusValue(), "stopped"))
	parent.mu.Lock()
	if err == nil {
		parent.batch.started++
		parent.batch.running++
		if childID != "" {
			parent.batch.childIDs = append(parent.batch.childIDs, childID)
		}
	} else if canceled {
		parent.batch.stopped++
	} else {
		parent.batch.failed++
	}
	completed := parent.batch.completed
	failed := parent.batch.failed
	stopped := parent.batch.stopped
	running := parent.batch.running
	total := parent.batch.total
	parent.mu.Unlock()
	if err != nil {
		if canceled {
			log.Warn("batch child launch canceled", "version", version, "repo_label", fallbackText(repoID, "unknown"))
			log.Info("batch ingest progress", "finished", completed, "failed", failed, "stopped", stopped, "running", running, "total", total)
			return
		}
		log.Error("batch child launch failed", "version", version, "repo_label", fallbackText(repoID, "unknown"), "err", err)
		log.Info("batch ingest progress", "finished", completed, "failed", failed, "stopped", stopped, "running", running, "total", total)
		return
	}
	log.Debug("batch child started", "child_id", childID, "version", version, "repo_label", fallbackText(repoID, "unknown"))
}

// recordBatchChildCompletion updates batch aggregate counters and writes one child completion event.
func (s *tuiService) recordBatchChildCompletion(parent *inspectInstance, childID string, version string, repoID string, status string, err error, log *logger.Logger) {
	if parent == nil || parent.batch == nil || log == nil {
		return
	}
	version = strings.TrimSpace(version)
	childID = strings.TrimSpace(childID)
	repoID = strings.TrimSpace(repoID)
	status = strings.TrimSpace(strings.ToLower(status))
	parent.mu.Lock()
	if parent.batch.running > 0 {
		parent.batch.running--
	}
	parent.batch.completed++
	switch status {
	case "stopped", "stopping":
		parent.batch.stopped++
	case "completed":
		// No additional counter update needed for successful completion.
	default:
		if err == nil {
			err = fmt.Errorf("batch child finished with unexpected status %q", fallbackText(status, "unknown"))
		}
	}
	if err != nil && status != "stopped" && status != "stopping" {
		parent.batch.failed++
	}
	completed := parent.batch.completed
	failed := parent.batch.failed
	stopped := parent.batch.stopped
	running := parent.batch.running
	total := parent.batch.total
	parent.mu.Unlock()
	switch status {
	case "stopped", "stopping":
		log.Warn("batch child stopped", "child_id", childID, "version", version, "repo_label", fallbackText(repoID, "unknown"))
	case "completed":
		log.Debug("batch child completed", "child_id", childID, "version", version, "repo_label", fallbackText(repoID, "unknown"))
	default:
		log.Error("batch child failed", "child_id", childID, "version", version, "repo_label", fallbackText(repoID, "unknown"), "err", err)
	}
	log.Info("batch ingest progress", "finished", completed, "failed", failed, "stopped", stopped, "running", running, "total", total)
}

// finishBatchInspect finalizes parent batch status and emits one aggregate completion log.
func (s *tuiService) finishBatchInspect(parent *inspectInstance, log *logger.Logger, launchFailures int) error {
	if parent == nil || parent.batch == nil || log == nil {
		return nil
	}
	parent.mu.RLock()
	completed := parent.batch.completed
	failed := parent.batch.failed
	stopped := parent.batch.stopped
	running := parent.batch.running
	total := parent.batch.total
	parent.mu.RUnlock()
	if strings.EqualFold(parent.statusValue(), "stopping") || strings.EqualFold(parent.statusValue(), "stopped") {
		parent.setStatus("stopped")
		log.Info("batch ingest stopped", "finished", completed, "failed", failed, "stopped", stopped, "running", running, "total", total)
		return nil
	}
	if failed > 0 || stopped > 0 || launchFailures > 0 {
		parent.setStatus("error")
		err := fmt.Errorf("batch ingest completed with failures (%d failed, %d stopped of %d)", failed, stopped, total)
		log.Error("batch ingest completed with failures", "finished", completed, "failed", failed, "stopped", stopped, "running", running, "total", total)
		return err
	}
	parent.setStatus("completed")
	log.Info("batch ingest completed", "finished", completed, "failed", failed, "stopped", stopped, "running", running, "total", total)
	return nil
}

// nextInspectInstanceID returns the next stable inspect process identifier.
func (s *tuiService) nextInspectInstanceID() string {
	s.session.mu.Lock()
	defer s.session.mu.Unlock()
	s.session.nextInspectID++
	return fmt.Sprintf("inspect-%02d", s.session.nextInspectID)
}

// appendInspectRun registers one ingest process in the shared TUI session state.
func (s *tuiService) appendInspectRun(instance *inspectInstance) {
	if s == nil || s.session == nil || instance == nil {
		return
	}
	s.session.mu.Lock()
	defer s.session.mu.Unlock()
	s.session.inspectRuns = append(s.session.inspectRuns, instance)
}

// inspectRunSnapshot returns one stable copy of current inspect runs for safe iteration outside the session lock.
func (s *tuiService) inspectRunSnapshot() []*inspectInstance {
	if s == nil || s.session == nil {
		return nil
	}
	s.session.mu.RLock()
	defer s.session.mu.RUnlock()
	if len(s.session.inspectRuns) == 0 {
		return nil
	}
	snapshot := make([]*inspectInstance, len(s.session.inspectRuns))
	copy(snapshot, s.session.inspectRuns)
	return snapshot
}

// newInspectProcessLogger allocates one buffered process logger that also writes
// plain text to the configured aggregate log file and one per-process log file.
// An optional aggregate writer receives the same live stream, which allows batch
// parents to mirror child logs without sacrificing child-specific buffers.
func (s *tuiService) newInspectProcessLogger(instanceID string, aggregate io.Writer, includeFileLog bool) (*logBuffer, *logger.Logger, io.Closer, error) {
	logs := newLogBuffer(2000)
	writer := io.Writer(logs)
	var logCloser io.Closer
	if includeFileLog {
		combinedWriter, combinedCloser, err := CombineInteractiveProcessLogOutputs(logs, aggregate, s.runner.config.CLI.LogFile, instanceID)
		if err != nil {
			return nil, nil, nil, err
		}
		writer = combinedWriter
		logCloser = combinedCloser
	} else if aggregate != nil {
		writer = io.MultiWriter(logs, aggregate)
	}
	log := logger.New(writer)
	log.SetProcessLogStyles()
	log.SetColorProfile(termenv.ColorProfile())
	if err := ApplyLogLevel(log, s.runner.config.CLI.LogLevel); err != nil {
		if logCloser != nil {
			_ = logCloser.Close()
		}
		return nil, nil, nil, fmt.Errorf("apply process log level: %w", err)
	}
	log.SetPrefix(strings.TrimSpace(instanceID))
	return logs, log, logCloser, nil
}

// toTUIInspectInstance converts one internal ingest process into the TUI-facing process row.
func (s *tuiService) toTUIInspectInstance(instance *inspectInstance) *tui.InspectInstance {
	if s == nil || instance == nil {
		return nil
	}
	logFilePath := s.managedProcessLogPath(instance.ID)
	if instance.External {
		logFilePath = strings.TrimSpace(instance.LogFilePath)
		if logFilePath == "" {
			logFilePath = s.externalProcessLogPath(instance.ID)
		}
	}
	return &tui.InspectInstance{
		ID:          instance.ID,
		Title:       instance.titleValue(),
		StartedAt:   instance.StartedAt,
		Status:      instance.displayStatusValue(),
		LogFilePath: logFilePath,
		Logs:        instance.Logs,
		Done:        instance.Done,
	}
}

// inspectProcessTitle derives one human-readable process title from an inspect plan.
func inspectProcessTitle(plan tui.InspectPlan) string {
	repoLabel := strings.TrimSpace(inspectProcessRepoLabel(plan))
	if version := strings.TrimSpace(plan.Version); version != "" {
		if repoLabel != "" {
			return fmt.Sprintf("Ingest %s (%s)", version, repoLabel)
		}
		return "Ingest " + version
	}
	if ref := strings.TrimSpace(plan.Ref); ref != "" {
		if repoLabel != "" {
			return fmt.Sprintf("Ingest %s (%s)", ref, repoLabel)
		}
		return "Ingest " + ref
	}
	if branch := strings.TrimSpace(plan.Branch); branch != "" {
		if repoLabel != "" {
			return fmt.Sprintf("Ingest %s (%s)", branch, repoLabel)
		}
		return "Ingest " + branch
	}
	if repoLabel != "" {
		return "Ingest " + repoLabel
	}
	return ""
}

// inspectProcessRepoLabel derives one repo/module label for process titles and
// batch lifecycle logging.
func inspectProcessRepoLabel(plan tui.InspectPlan) string {
	if repoID := strings.TrimSpace(plan.Advanced.ArtifactID); repoID != "" {
		return repoID
	}
	base := ""
	if repoURL := strings.TrimSpace(plan.SourceURL); repoURL != "" {
		if repo, err := parseGitHubRepoURL(repoURL); err == nil {
			base = "github.com/" + repo.Owner + "/" + repo.Name
		} else {
			base = repoURL
		}
	}
	if base == "" {
		base = strings.TrimSpace(plan.SourceDir)
	}
	if base == "" {
		return ""
	}
	ref := strings.TrimSpace(plan.Version)
	if ref == "" {
		ref = strings.TrimSpace(plan.Ref)
	}
	parsed, ok := parseSemverTag(ref)
	if !ok || strings.TrimSpace(parsed.Prefix) == "" {
		return base
	}
	if strings.HasPrefix(base, "github.com/") {
		return base + "/" + strings.Trim(strings.TrimSpace(parsed.Prefix), "/")
	}
	return base
}

// inspectBatchRepoLabel derives one stable repo label for parent batch logs and process titles.
func inspectBatchRepoLabel(plan tui.InspectPlan) string {
	if repoID := strings.TrimSpace(plan.Advanced.ArtifactID); repoID != "" {
		return repoID
	}
	if repoURL := strings.TrimSpace(plan.SourceURL); repoURL != "" {
		if repo, err := parseGitHubRepoURL(repoURL); err == nil {
			return repo.Owner + "/" + repo.Name
		}
		return repoURL
	}
	if repoDir := strings.TrimSpace(plan.SourceDir); repoDir != "" {
		return repoDir
	}
	return "repo"
}

// expandInspectBatchPlans expands selected module versions into child inspect plans with unique run IDs.
func expandInspectBatchPlans(plan tui.InspectPlan) ([]tui.InspectPlan, error) {
	versions := make([]string, 0, len(plan.BatchVersions))
	seen := map[string]struct{}{}
	for _, raw := range plan.BatchVersions {
		version := strings.TrimSpace(raw)
		if version == "" {
			continue
		}
		if _, ok := seen[version]; ok {
			continue
		}
		seen[version] = struct{}{}
		versions = append(versions, version)
	}
	if len(versions) == 0 {
		return nil, fmt.Errorf("no module versions were selected")
	}
	baseRunID := strings.TrimSpace(plan.RunID)
	if baseRunID == "" {
		baseRunID = fmt.Sprintf("inspect-%s", time.Now().UTC().Format("20060102T150405Z"))
	}
	plans := make([]tui.InspectPlan, 0, len(versions))
	for index, version := range versions {
		next := plan
		next.BatchVersions = nil
		next.Version = version
		next.Ref = ""
		next.RunID = batchInspectRunID(baseRunID, version, index)
		plans = append(plans, next)
	}
	return plans, nil
}

// batchInspectRunID derives one child run id for a batch-expanded inspect plan.
func batchInspectRunID(baseRunID string, version string, index int) string {
	baseRunID = strings.TrimSpace(baseRunID)
	if baseRunID == "" {
		baseRunID = "inspect"
	}
	suffix := sanitizeInspectRunIDSegment(version)
	if suffix == "" {
		suffix = "batch"
	}
	return baseRunID + "-" + suffix + "-" + strconv.Itoa(index+1)
}

// sanitizeInspectRunIDSegment normalizes tag text into a safe inspect run id suffix.
func sanitizeInspectRunIDSegment(value string) string {
	value = strings.TrimSpace(strings.ToLower(value))
	if value == "" {
		return ""
	}
	replacer := strings.NewReplacer("/", "-", "\\", "-", "@", "-", " ", "-", ":", "-", ".", "-")
	value = replacer.Replace(value)
	value = strings.Trim(value, "-")
	for strings.Contains(value, "--") {
		value = strings.ReplaceAll(value, "--", "-")
	}
	return value
}

// StopInspect stops a running ingest job by ID.
func (s *tuiService) StopInspect(_ context.Context, id string) error {
	if s == nil || s.session == nil {
		return fmt.Errorf("tui service is not initialized")
	}
	id = strings.TrimSpace(id)
	if id == "" {
		return fmt.Errorf("inspect instance id is required")
	}
	for _, instance := range s.inspectRunSnapshot() {
		if instance == nil || strings.TrimSpace(instance.ID) != id {
			continue
		}
		status := instance.statusValue()
		switch status {
		case "stopped", "completed", "error", "stopping":
			return nil
		}
		if instance.Cancel == nil {
			return fmt.Errorf("inspect instance %q cannot be stopped", id)
		}
		instance.setStatus("stopping")
		instance.Cancel()
		return nil
	}
	return fmt.Errorf("inspect instance %q not found", id)
}

// DismissInspect removes a terminal ingest instance from the session process list.
func (s *tuiService) DismissInspect(_ context.Context, id string) error {
	if s == nil || s.session == nil {
		return fmt.Errorf("tui service is not initialized")
	}
	id = strings.TrimSpace(id)
	if id == "" {
		return fmt.Errorf("inspect instance id is required")
	}
	s.session.mu.Lock()
	defer s.session.mu.Unlock()
	for index, instance := range s.session.inspectRuns {
		if instance == nil || strings.TrimSpace(instance.ID) != id {
			continue
		}
		status := strings.TrimSpace(strings.ToLower(instance.statusValue()))
		if !isDismissableInspectStatus(status) {
			return fmt.Errorf("inspect instance %q is not terminal (status: %s)", id, fallbackText(status, "unknown"))
		}
		if instance.External {
			registryPath, err := inspectRuntimeRegistryPathForConfig(s.runner.config)
			if err != nil {
				return err
			}
			if err := removeInspectRuntimeRegistryEntry(registryPath, strings.TrimSpace(instance.RegistryKey), instance.PID); err != nil {
				return err
			}
		}
		s.session.inspectRuns = append(s.session.inspectRuns[:index], s.session.inspectRuns[index+1:]...)
		return nil
	}
	return fmt.Errorf("inspect instance %q not found", id)
}

// isDismissableMCPStatus reports whether an MCP instance can be dismissed from TUI state.
func isDismissableMCPStatus(status string) bool {
	switch strings.TrimSpace(strings.ToLower(status)) {
	case "stopped", "error":
		return true
	default:
		return false
	}
}

// isDismissableInspectStatus reports whether an ingest instance can be dismissed from TUI state.
func isDismissableInspectStatus(status string) bool {
	switch strings.TrimSpace(strings.ToLower(status)) {
	case "stopped", "completed", "error":
		return true
	default:
		return false
	}
}

// resolveInspectRepoSelection fills inspect options that require a concrete repo selection before launch.
func (s *tuiService) resolveInspectRepoSelection(ctx context.Context, options inspectOptions) (inspectOptions, error) {
	repoURL := strings.TrimSpace(options.SourceURL)
	if repoURL == "" {
		return options, nil
	}
	if strings.TrimSpace(resolveRequestedRef(options.Ref, options.Version)) != "" {
		return options, nil
	}
	info, err := resolveRepoVersionForInspectStart(s, ctx, repoURL, options.RunID, options.Branch)
	if err != nil {
		return options, err
	}
	options.RunID = strings.TrimSpace(info.RunID)
	if strings.TrimSpace(options.Branch) == "" {
		options.Branch = strings.TrimSpace(info.DefaultBranch)
	}
	if info.Versioned {
		return options, nil
	}
	source, err := resolveRepoSourceForInspectStart(repoSourceOptions{
		SourceURL: repoURL,
		RunID:     options.RunID,
		TempDir:   resolveIngestTempBase(s.runner.config),
		Ctx:       ctx,
	})
	if err != nil {
		return options, err
	}
	branch := strings.TrimSpace(options.Branch)
	commit := ""
	if branch != "" && !strings.EqualFold(branch, "HEAD") {
		commit, err = resolveCommitHashForInspectStart(ctx, source.RepoRoot, branch)
		if err != nil {
			return options, fmt.Errorf("resolve commit ref for branch %q: %w", branch, err)
		}
	} else {
		_, commit, err = gitMetadataForInspectStart(ctx, source.RepoRoot)
		if err != nil {
			return options, fmt.Errorf("resolve commit ref: %w", err)
		}
	}
	commit = strings.TrimSpace(commit)
	if commit == "" {
		return options, fmt.Errorf("resolve commit ref: commit hash is empty")
	}
	options.Ref = commit
	options.Version = ""
	return options, nil
}

// SaveTUISettings persists launch preferences into the resolved config file.
func (s *tuiService) SaveTUISettings(_ context.Context, patch tui.TUISettingsPatch) error {
	if s == nil || s.runner == nil {
		return fmt.Errorf("tui service is not initialized")
	}
	path := strings.TrimSpace(s.runner.config.Meta.ConfigPath)
	if path == "" {
		resolved, err := resolveConfigPath("")
		if err != nil {
			return err
		}
		path = strings.TrimSpace(resolved)
	}
	if path == "" {
		path = defaultConfigRelativePath()
	}
	absPath := path
	if !filepath.IsAbs(absPath) {
		next, err := filepath.Abs(absPath)
		if err == nil {
			absPath = next
		}
	}
	config := core.Config{}
	if fileExists(absPath) {
		if _, err := toml.DecodeFile(absPath, &config); err != nil {
			return fmt.Errorf("decode config file: %w", err)
		}
	}
	config = mergeConfig(core.DefaultConfig(), config)
	if patch.ShowHomeOnStartup != nil {
		value := *patch.ShowHomeOnStartup
		config.TUI.ShowHomeOnStartup = &value
	}
	if patch.ShowPrereqSetupOnStartup != nil {
		value := *patch.ShowPrereqSetupOnStartup
		config.TUI.ShowPrereqSetupOnStartup = &value
	}
	if patch.ShowPlannerProgress != nil {
		value := *patch.ShowPlannerProgress
		config.TUI.ShowPlannerProgress = &value
	}
	if patch.ConfirmAutoPorts != nil {
		value := *patch.ConfirmAutoPorts
		config.TUI.ConfirmAutoPorts = &value
	}
	if err := os.MkdirAll(filepath.Dir(absPath), 0o755); err != nil {
		return fmt.Errorf("create config dir: %w", err)
	}
	buffer := &bytes.Buffer{}
	encoder := toml.NewEncoder(buffer)
	if err := encoder.Encode(config); err != nil {
		return fmt.Errorf("encode config file: %w", err)
	}
	if err := os.WriteFile(absPath, buffer.Bytes(), 0o600); err != nil {
		return fmt.Errorf("write config file: %w", err)
	}
	if s.runner.config.Meta.ConfigPath == "" {
		s.runner.config.Meta.ConfigPath = absPath
	}
	if patch.ShowHomeOnStartup != nil {
		value := *patch.ShowHomeOnStartup
		s.runner.config.TUI.ShowHomeOnStartup = &value
	}
	if patch.ShowPrereqSetupOnStartup != nil {
		value := *patch.ShowPrereqSetupOnStartup
		s.runner.config.TUI.ShowPrereqSetupOnStartup = &value
	}
	if patch.ShowPlannerProgress != nil {
		value := *patch.ShowPlannerProgress
		s.runner.config.TUI.ShowPlannerProgress = &value
	}
	if patch.ConfirmAutoPorts != nil {
		value := *patch.ConfirmAutoPorts
		s.runner.config.TUI.ConfirmAutoPorts = &value
	}
	return nil
}

// LLMConfigReport returns the resolved LLM configuration report.
func (s *tuiService) LLMConfigReport(_ context.Context) (string, error) {
	if s == nil || s.runner == nil {
		return "", fmt.Errorf("tui service is not initialized")
	}
	return buildLLMConfigReport(s.runner.config)
}

// ResolveRepoVersion loads version metadata for a GitHub repo URL scoped to one branch lineage.
func (s *tuiService) ResolveRepoVersion(ctx context.Context, repoURL string, runID string, branch string) (tui.RepoVersionOptions, error) {
	if s == nil || s.runner == nil {
		return tui.RepoVersionOptions{}, fmt.Errorf("tui service is not initialized")
	}
	s.logDebug("tui resolve repo version", "source_url", repoURL, "run_id", runID, "branch", branch)
	runID = strings.TrimSpace(runID)
	if runID == "" {
		runID = fmt.Sprintf("inspect-%s", time.Now().UTC().Format("20060102T150405Z"))
	}
	source, err := resolveRepoSource(repoSourceOptions{
		SourceURL: strings.TrimSpace(repoURL),
		RunID:     runID,
		TempDir:   resolveIngestTempBase(s.runner.config),
		Ctx:       ctx,
	})
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	latestRelease := ""
	if source.SourceURL != "" {
		release, err := latestGitHubRelease(ctx, source.Owner, source.Name)
		if err != nil {
			s.logWarn("github latest release lookup failed", "err", err, "source_url", source.SourceURL)
		} else {
			latestRelease = release
		}
	}
	defaultBranch, err := repoDefaultBranch(ctx, source.RepoRoot)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	requestedBranch := strings.TrimSpace(branch)
	selectedBranch := requestedBranch
	if selectedBranch == "" {
		candidateBranch := strings.TrimSpace(defaultBranch)
		if candidateBranch != "" {
			if _, refErr := repoRefForBranch(ctx, source.RepoRoot, candidateBranch); refErr == nil {
				selectedBranch = candidateBranch
			}
		}
	}
	latestTag, err := gitLatestTagForRef(ctx, source.RepoRoot, selectedBranch)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	latestSemver, err := gitLatestSemverTagForRef(ctx, source.RepoRoot, selectedBranch)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	currentPackageVersion, err := gitLatestStableSemverTagForRef(ctx, source.RepoRoot, selectedBranch)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	commitOptions, err := listRepoCommitOptionsForRef(ctx, source.RepoRoot, selectedBranch, 5)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	versionOptions, err := listRepoVersionOptionsForRef(ctx, source.RepoRoot, selectedBranch, 250)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	moduleLatestOptions := buildRepoModuleLatestOptions(versionOptions)
	branchOptions, err := listRepoBranchOptions(ctx, source.RepoRoot, 250, defaultBranch)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	branchHeadRelation, branchHeadAhead, branchHeadBehind, err := resolveRepoVersionHeadRelation(ctx, source.RepoRoot, selectedBranch, currentPackageVersion)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	resolvedDefaultBranch := strings.TrimSpace(defaultBranch)
	if requestedBranch == "" && selectedBranch == "" {
		resolvedDefaultBranch = ""
	}
	return tui.RepoVersionOptions{
		RunID:                 runID,
		LatestRelease:         strings.TrimSpace(latestRelease),
		LatestTag:             strings.TrimSpace(latestTag),
		LatestSemver:          strings.TrimSpace(latestSemver),
		CurrentPackageVersion: strings.TrimSpace(currentPackageVersion),
		BranchHeadRelation:    branchHeadRelation,
		BranchHeadAhead:       branchHeadAhead,
		BranchHeadBehind:      branchHeadBehind,
		DefaultBranch:         resolvedDefaultBranch,
		Versioned:             len(versionOptions) > 0,
		BranchOptions:         branchOptions,
		VersionOptions:        versionOptions,
		ModuleLatestOptions:   moduleLatestOptions,
		CommitOptions:         commitOptions,
	}, nil
}

// KnownGitHubRepoInputs returns known ingested repo suggestions for inspect source input.
func (s *tuiService) KnownGitHubRepoInputs(ctx context.Context) ([]tui.KnownGitHubRepoOption, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	if s.runner.storage == nil {
		return nil, nil
	}
	parseDataEnvelope := func(raw []byte) []byte {
		var envelope struct {
			Data json.RawMessage `json:"data"`
		}
		if err := json.Unmarshal(raw, &envelope); err == nil && len(envelope.Data) > 0 {
			return envelope.Data
		}
		return raw
	}
	query := `{
  indexes(func: type(artifact.Index)) { artifact_id default_branch }
  metadata(func: type(artifact.Metadata)) { artifact_id branch }
}`
	raw, err := s.runner.storage.Query(ctx, query, nil)
	if err != nil {
		return nil, err
	}
	raw = parseDataEnvelope(raw)
	var result struct {
		Indexes  []repoRefRow `json:"indexes"`
		Metadata []repoRefRow `json:"metadata"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("decode known repo inputs: %w", err)
	}
	type knownRepoCandidate struct {
		option   tui.KnownGitHubRepoOption // option is the picker row persisted for one repo identity.
		priority int                       // priority prefers artifact.Index rows over metadata/fallback rows.
	}
	candidates := map[string]knownRepoCandidate{}
	sourcePriority := func(source string) int {
		switch strings.TrimSpace(source) {
		case "artifact.Index":
			return 3
		case "artifact.Metadata":
			return 2
		default:
			return 1
		}
	}
	appendOption := func(repoID string, source string) {
		repoID = strings.TrimSpace(repoID)
		if repoID == "" {
			return
		}
		if idx := strings.Index(repoID, "@"); idx >= 0 {
			repoID = strings.TrimSpace(repoID[:idx])
		}
		if repoID == "" {
			return
		}
		input, ok := ownerRepoFromRepoID(repoID)
		var display string
		if ok {
			display = input
		} else {
			display = fmt.Sprintf("%s (non-GitHub artifact_id)", repoID)
		}
		if !ok {
			// Preserve non-GitHub rows in picker visibility using canonical repo identity only.
			input = repoID
		}
		key := strings.ToLower(strings.TrimSpace(input))
		if key == "" {
			return
		}
		candidate := knownRepoCandidate{
			option: tui.KnownGitHubRepoOption{
				Input:   input,
				Display: display,
			},
			priority: sourcePriority(source),
		}
		existing, exists := candidates[key]
		if exists && existing.priority >= candidate.priority {
			return
		}
		candidates[key] = candidate
	}
	for _, row := range result.Indexes {
		appendOption(row.ArtifactID, "artifact.Index")
	}
	for _, row := range result.Metadata {
		appendOption(row.ArtifactID, "artifact.Metadata")
	}
	if len(candidates) <= 1 {
		fallbackQuery := `{
  refs(func: has(artifact_id)) { artifact_id branch default_branch }
}`
		fallbackRaw, fallbackErr := s.runner.storage.Query(ctx, fallbackQuery, nil)
		if fallbackErr == nil {
			fallbackRaw = parseDataEnvelope(fallbackRaw)
			var fallback struct {
				Refs []repoRefRow `json:"refs"`
			}
			if err := json.Unmarshal(fallbackRaw, &fallback); err == nil {
				for _, row := range fallback.Refs {
					appendOption(row.ArtifactID, "repo.Any")
				}
			}
		}
	}
	options := make([]tui.KnownGitHubRepoOption, 0, len(candidates))
	for _, candidate := range candidates {
		options = append(options, tui.KnownGitHubRepoOption{
			Input:   candidate.option.Input,
			Display: candidate.option.Display,
		})
	}
	sort.Slice(options, func(left int, right int) bool {
		leftDisplay := strings.ToLower(strings.TrimSpace(options[left].Display))
		rightDisplay := strings.ToLower(strings.TrimSpace(options[right].Display))
		if leftDisplay == rightDisplay {
			return strings.ToLower(strings.TrimSpace(options[left].Input)) < strings.ToLower(strings.TrimSpace(options[right].Input))
		}
		return leftDisplay < rightDisplay
	})
	return options, nil
}

// RepoDeleteOptions returns deduplicated repo IDs for the TUI delete flow.
func (s *tuiService) RepoDeleteOptions(ctx context.Context) ([]tui.RepoDeleteOption, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	if s.runner.storage == nil {
		return nil, nil
	}
	query := `{
  indexes(func: type(artifact.Index)) { artifact_id default_branch index_json }
  metadata(func: type(artifact.Metadata)) { artifact_id branch }
}`
	raw, err := s.runner.storage.Query(ctx, query, nil)
	if err != nil {
		return nil, err
	}
	raw = parseDgraphDataEnvelope(raw)
	var result struct {
		Indexes  []repoDeleteIndexRow    `json:"indexes"`
		Metadata []repoDeleteMetadataRow `json:"metadata"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("decode repo delete options: %w", err)
	}
	entries := map[string]*tui.RepoDeleteOption{}
	branchSets := map[string]map[string]struct{}{}
	ensureEntry := func(repoID string) *tui.RepoDeleteOption {
		repoID = strings.TrimSpace(repoID)
		if repoID == "" {
			return nil
		}
		entry, ok := entries[repoID]
		if !ok {
			display := repoID
			if input, ok := ownerRepoFromRepoID(repoID); ok {
				display = input
			}
			entry = &tui.RepoDeleteOption{
				ArtifactID: repoID,
				Display:    display,
			}
			entries[repoID] = entry
		}
		if _, ok := branchSets[repoID]; !ok {
			branchSets[repoID] = map[string]struct{}{}
		}
		return entry
	}
	appendMetadataBranch := func(repoID string, branch string) {
		entry := ensureEntry(repoID)
		if entry == nil {
			return
		}
		branch = strings.TrimSpace(branch)
		if branch == "" {
			branchSets[entry.ArtifactID]["__legacy_unscoped__"] = struct{}{}
			return
		}
		branchSets[entry.ArtifactID][branch] = struct{}{}
	}
	for _, row := range result.Indexes {
		entry := ensureEntry(row.ArtifactID)
		if entry == nil {
			continue
		}
		entry.DefaultBranch = strings.TrimSpace(row.DefaultBranch)
		if entry.DefaultBranch != "" {
			branchSets[entry.ArtifactID][entry.DefaultBranch] = struct{}{}
		}
		if strings.TrimSpace(row.IndexJSON) != "" {
			var index core.ArtifactIndex
			if err := json.Unmarshal([]byte(row.IndexJSON), &index); err == nil {
				for _, branch := range index.Branches {
					name := strings.TrimSpace(branch.ArtifactRef.Branch)
					if name == "" {
						branchSets[entry.ArtifactID]["__legacy_unscoped__"] = struct{}{}
						continue
					}
					branchSets[entry.ArtifactID][name] = struct{}{}
				}
			}
		}
	}
	for _, row := range result.Metadata {
		appendMetadataBranch(row.ArtifactID, row.Branch)
	}
	fallbackQuery := `{
  refs(func: has(artifact_id)) { artifact_id branch default_branch }
}`
	fallbackRaw, fallbackErr := s.runner.storage.Query(ctx, fallbackQuery, nil)
	if fallbackErr == nil {
		fallbackRaw = parseDgraphDataEnvelope(fallbackRaw)
		var fallback struct {
			Refs []repoRefRow `json:"refs"`
		}
		if err := json.Unmarshal(fallbackRaw, &fallback); err == nil {
			for _, row := range fallback.Refs {
				entry := ensureEntry(row.ArtifactID)
				if entry == nil {
					continue
				}
				if entry.DefaultBranch == "" {
					entry.DefaultBranch = strings.TrimSpace(row.DefaultBranch)
				}
				if entry.DefaultBranch != "" {
					branchSets[entry.ArtifactID][entry.DefaultBranch] = struct{}{}
				}
				appendMetadataBranch(row.ArtifactID, row.Branch)
			}
		}
	}
	options := make([]tui.RepoDeleteOption, 0, len(entries))
	for repoID, entry := range entries {
		entry.BranchCount = len(branchSets[repoID])
		if entry.BranchCount == 0 {
			entry.BranchCount = 1
		}
		options = append(options, *entry)
	}
	sort.Slice(options, func(left int, right int) bool {
		leftDisplay := strings.ToLower(strings.TrimSpace(options[left].Display))
		rightDisplay := strings.ToLower(strings.TrimSpace(options[right].Display))
		if leftDisplay == rightDisplay {
			return strings.ToLower(strings.TrimSpace(options[left].ArtifactID)) < strings.ToLower(strings.TrimSpace(options[right].ArtifactID))
		}
		return leftDisplay < rightDisplay
	})
	return options, nil
}

// RepoDeletePreview returns branch and index details for one repo deletion confirmation.
func (s *tuiService) RepoDeletePreview(ctx context.Context, repoID string) (tui.RepoDeletePreview, error) {
	if s == nil || s.runner == nil {
		return tui.RepoDeletePreview{}, fmt.Errorf("tui service is not initialized")
	}
	if s.runner.storage == nil {
		return tui.RepoDeletePreview{}, fmt.Errorf("storage is not initialized")
	}
	repoID = strings.TrimSpace(repoID)
	if repoID == "" {
		return tui.RepoDeletePreview{}, fmt.Errorf("artifact_id is empty")
	}
	preview := tui.RepoDeletePreview{ArtifactID: repoID}
	branchMap := map[string]tui.RepoDeleteBranch{}
	index, ok, err := s.runner.storage.LoadArtifactIndex(ctx, repoID)
	if err != nil {
		return tui.RepoDeletePreview{}, err
	}
	if ok {
		preview.HasRepoIndex = true
		preview.DefaultBranch = strings.TrimSpace(index.DefaultBranch)
		for _, branch := range index.Branches {
			appendRepoDeletePreviewBranch(&preview, branchMap, branch.ArtifactRef.Branch, branch.CurrentSnapshot, branch.LastProcessedCommit)
		}
	}
	query := fmt.Sprintf(`{
  metadata(func: eq(artifact_id, %q)) @filter(type(artifact.Metadata)) { artifact_id branch }
}`, repoID)
	raw, err := s.runner.storage.Query(ctx, query, nil)
	if err != nil {
		return tui.RepoDeletePreview{}, err
	}
	raw = parseDgraphDataEnvelope(raw)
	var result struct {
		Metadata []repoDeleteMetadataRow `json:"metadata"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return tui.RepoDeletePreview{}, fmt.Errorf("decode repo delete preview: %w", err)
	}
	for _, row := range result.Metadata {
		if strings.TrimSpace(row.ArtifactID) != repoID {
			continue
		}
		appendRepoDeletePreviewBranch(&preview, branchMap, row.Branch, 0, "")
	}
	if len(branchMap) == 0 && !preview.HasRepoIndex {
		fallbackQuery := fmt.Sprintf(`{
  refs(func: eq(artifact_id, %q)) { artifact_id branch default_branch }
}`, repoID)
		fallbackRaw, fallbackErr := s.runner.storage.Query(ctx, fallbackQuery, nil)
		if fallbackErr == nil {
			fallbackRaw = parseDgraphDataEnvelope(fallbackRaw)
			var fallback struct {
				Refs []repoRefRow `json:"refs"`
			}
			if err := json.Unmarshal(fallbackRaw, &fallback); err == nil {
				for _, row := range fallback.Refs {
					if strings.TrimSpace(row.ArtifactID) != repoID {
						continue
					}
					if preview.DefaultBranch == "" {
						preview.DefaultBranch = strings.TrimSpace(row.DefaultBranch)
					}
					appendRepoDeletePreviewBranch(&preview, branchMap, row.Branch, 0, "")
				}
			}
		}
	}
	if len(branchMap) == 0 && !preview.HasRepoIndex {
		return tui.RepoDeletePreview{}, fmt.Errorf("repo %q was not found", repoID)
	}
	preview.Branches = make([]tui.RepoDeleteBranch, 0, len(branchMap))
	for _, branch := range branchMap {
		preview.Branches = append(preview.Branches, branch)
	}
	sort.Slice(preview.Branches, func(left int, right int) bool {
		leftName := strings.ToLower(strings.TrimSpace(preview.Branches[left].Name))
		rightName := strings.ToLower(strings.TrimSpace(preview.Branches[right].Name))
		leftIsDefault := strings.TrimSpace(preview.Branches[left].Name) == preview.DefaultBranch && preview.DefaultBranch != ""
		rightIsDefault := strings.TrimSpace(preview.Branches[right].Name) == preview.DefaultBranch && preview.DefaultBranch != ""
		if leftIsDefault != rightIsDefault {
			return leftIsDefault
		}
		leftIsLegacy := preview.Branches[left].LegacyUnscoped
		rightIsLegacy := preview.Branches[right].LegacyUnscoped
		if leftIsLegacy != rightIsLegacy {
			return !leftIsLegacy
		}
		if leftName == rightName {
			return strings.TrimSpace(preview.Branches[left].Name) < strings.TrimSpace(preview.Branches[right].Name)
		}
		return leftName < rightName
	})
	return preview, nil
}

// DeleteRepoBranch removes one named branch lineage for a repo.
func (s *tuiService) DeleteRepoBranch(ctx context.Context, repoID string, branch string) error {
	if s == nil || s.runner == nil {
		return fmt.Errorf("tui service is not initialized")
	}
	if s.runner.storage == nil {
		return fmt.Errorf("storage is not initialized")
	}
	if strings.TrimSpace(branch) == "" {
		return fmt.Errorf("branch is empty")
	}
	repoID = strings.TrimSpace(repoID)
	branch = strings.TrimSpace(branch)
	s.logInfo("tui repo branch delete requested", "artifact_id", repoID, "branch", branch)
	serviceLogger := s.runner.logger
	if serviceLogger == nil {
		serviceLogger = logger.New(io.Discard)
	}
	if err := deleteRepoBranch(ctx, s.runner.storage, s.runner.config.Dgraph.Addr, serviceLogger, repoID, branch); err != nil {
		s.logWarn("tui repo branch delete failed", "artifact_id", repoID, "branch", branch, "err", err)
		return err
	}
	report, err := auditRepoDeleteBranch(ctx, s.runner.storage, repoID, branch)
	if err != nil {
		s.logWarn("tui repo branch delete audit failed", "artifact_id", repoID, "branch", branch, "err", err)
		return err
	}
	if !report.clean() {
		tuiReport := toTUIRepoDeleteAuditReport(report)
		s.logWarn("tui repo branch delete audit incomplete", append(repoDeleteAuditLogFields(tuiReport), "remaining_total", tuiReport.RemainingCount)...)
		return &tui.RepoDeleteAuditError{Report: tuiReport}
	}
	s.logInfo("tui repo branch delete audit clean", append(repoDeleteAuditLogFields(toTUIRepoDeleteAuditReport(report)), "remaining_total", 0)...)
	return nil
}

// DeleteRepo removes all branch-scoped ingested data for one repo.
func (s *tuiService) DeleteRepo(ctx context.Context, repoID string) error {
	if s == nil || s.runner == nil {
		return fmt.Errorf("tui service is not initialized")
	}
	if s.runner.storage == nil {
		return fmt.Errorf("storage is not initialized")
	}
	repoID = strings.TrimSpace(repoID)
	s.logInfo("tui repo delete requested", "artifact_id", repoID)
	serviceLogger := s.runner.logger
	if serviceLogger == nil {
		serviceLogger = logger.New(io.Discard)
	}
	if err := deleteRepo(ctx, s.runner.storage, s.runner.config.Dgraph.Addr, serviceLogger, repoID); err != nil {
		s.logWarn("tui repo delete failed", "artifact_id", repoID, "err", err)
		return err
	}
	report, err := auditRepoDelete(ctx, s.runner.storage, repoID)
	if err != nil {
		s.logWarn("tui repo delete audit failed", "artifact_id", repoID, "err", err)
		return err
	}
	if !report.clean() {
		tuiReport := toTUIRepoDeleteAuditReport(report)
		s.logWarn("tui repo delete audit incomplete", append(repoDeleteAuditLogFields(tuiReport), "remaining_total", tuiReport.RemainingCount)...)
		return &tui.RepoDeleteAuditError{Report: tuiReport}
	}
	s.logInfo("tui repo delete audit clean", append(repoDeleteAuditLogFields(toTUIRepoDeleteAuditReport(report)), "remaining_total", 0)...)
	return nil
}

// repoDeleteBranchDisplay renders one branch label for deletion flows.
func repoDeleteBranchDisplay(branch string) string {
	branch = strings.TrimSpace(branch)
	if branch == "" {
		return "(legacy unscoped artifact_ref)"
	}
	return branch
}

// toTUIRepoDeleteAuditReport converts an internal audit report into the TUI-facing audit payload.
func toTUIRepoDeleteAuditReport(report repoDeleteAuditReport) tui.RepoDeleteAuditReport {
	tuiReport := tui.RepoDeleteAuditReport{
		ArtifactID:     strings.TrimSpace(report.repoID),
		Branch:         strings.TrimSpace(report.branch),
		ScopeLabel:     strings.TrimSpace(report.scopeLabel),
		RemainingCount: report.remainingCount,
		AffectedChecks: make([]tui.RepoDeleteAuditCheck, 0, len(report.checks)),
	}
	for _, check := range report.checks {
		if check.count <= 0 {
			continue
		}
		tuiReport.AffectedChecks = append(tuiReport.AffectedChecks, tui.RepoDeleteAuditCheck{
			Label: check.label,
			Count: check.count,
		})
	}
	return tuiReport
}

// repoDeleteAuditLogFields formats one audit report into structured logger fields.
func repoDeleteAuditLogFields(report tui.RepoDeleteAuditReport) []any {
	fields := []any{
		"artifact_id", strings.TrimSpace(report.ArtifactID),
		"scope", strings.TrimSpace(report.ScopeLabel),
	}
	if branch := strings.TrimSpace(report.Branch); branch != "" {
		fields = append(fields, "branch", branch)
	}
	for _, check := range report.AffectedChecks {
		key := strings.ToLower(strings.ReplaceAll(strings.TrimSpace(check.Label), " ", "_"))
		key = strings.ReplaceAll(key, ".", "_")
		if key == "" {
			continue
		}
		fields = append(fields, key, check.Count)
	}
	return fields
}

// ResolveRepoCommits loads commit picker metadata for a GitHub repo URL scoped to one branch lineage.
func (s *tuiService) ResolveRepoCommits(ctx context.Context, repoURL string, runID string, branch string, limit int) ([]tui.RepoCommitOption, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	runID = strings.TrimSpace(runID)
	if runID == "" {
		runID = fmt.Sprintf("inspect-%s", time.Now().UTC().Format("20060102T150405Z"))
	}
	source, err := resolveRepoSource(repoSourceOptions{
		SourceURL: strings.TrimSpace(repoURL),
		RunID:     runID,
		TempDir:   resolveIngestTempBase(s.runner.config),
		Ctx:       ctx,
	})
	if err != nil {
		return nil, err
	}
	return listRepoCommitOptionsForRef(ctx, source.RepoRoot, branch, limit)
}

// listRepoCommitOptionsForRef parses branch-scoped `git log --oneline --decorate` output into picker rows.
func listRepoCommitOptionsForRef(ctx context.Context, repoRoot string, ref string, limit int) ([]tui.RepoCommitOption, error) {
	if limit <= 0 {
		limit = 5
	}
	args := []string{"log", "--oneline", "--decorate", fmt.Sprintf("-%d", limit)}
	resolvedRef, err := repoRefForBranch(ctx, repoRoot, ref)
	if err != nil {
		return nil, err
	}
	if resolvedRef = strings.TrimSpace(resolvedRef); resolvedRef != "" {
		args = append(args, resolvedRef)
	}
	logOutput, err := runGit(ctx, repoRoot, args...)
	if err != nil {
		return nil, err
	}
	options := make([]tui.RepoCommitOption, 0, limit)
	seen := make(map[string]struct{}, limit)
	for _, line := range strings.Split(logOutput, "\n") {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		fields := strings.Fields(line)
		if len(fields) == 0 {
			continue
		}
		hash := strings.TrimSpace(fields[0])
		if !isLikelyGitHash(hash) {
			continue
		}
		if _, ok := seen[hash]; ok {
			continue
		}
		seen[hash] = struct{}{}
		remainder := strings.TrimSpace(strings.TrimPrefix(line, hash))
		options = append(options, tui.RepoCommitOption{
			Hash:    hash,
			Display: formatRepoOptionDisplay(hash, remainder),
		})
	}
	return options, nil
}

// repoRefRow captures repo ref fields from DQL query responses.
type repoRefRow struct {
	ArtifactID    string `json:"artifact_id"`
	Branch        string `json:"branch"`
	DefaultBranch string `json:"default_branch"`
}

// repoDeleteIndexRow captures repo index fields used by the repo delete flow.
type repoDeleteIndexRow struct {
	ArtifactID    string `json:"artifact_id"`
	DefaultBranch string `json:"default_branch"`
	IndexJSON     string `json:"index_json"`
}

// repoDeleteMetadataRow captures artifact metadata fields used by the repo delete flow.
type repoDeleteMetadataRow struct {
	ArtifactID string `json:"artifact_id"`
	Branch     string `json:"branch"`
}

// appendRepoDeletePreviewBranch merges one discovered lineage into the delete preview.
func appendRepoDeletePreviewBranch(preview *tui.RepoDeletePreview, branchMap map[string]tui.RepoDeleteBranch, branch string, currentSnapshot int64, lastProcessedCommit string) {
	if preview == nil || branchMap == nil {
		return
	}
	name := strings.TrimSpace(branch)
	if name == "" {
		if _, exists := branchMap[name]; !exists {
			preview.LegacyUnscopedCount++
		}
	}
	if existing, ok := branchMap[name]; ok {
		if existing.CurrentSnapshot == 0 && currentSnapshot > 0 {
			existing.CurrentSnapshot = currentSnapshot
		}
		if existing.LastProcessedCommit == "" && strings.TrimSpace(lastProcessedCommit) != "" {
			existing.LastProcessedCommit = strings.TrimSpace(lastProcessedCommit)
		}
		existing.LegacyUnscoped = existing.LegacyUnscoped || name == ""
		existing.Display = repoDeleteBranchDisplay(name)
		branchMap[name] = existing
		return
	}
	branchMap[name] = tui.RepoDeleteBranch{
		Name:                name,
		Display:             repoDeleteBranchDisplay(name),
		CurrentSnapshot:     currentSnapshot,
		LastProcessedCommit: strings.TrimSpace(lastProcessedCommit),
		LegacyUnscoped:      name == "",
	}
}

// ownerRepoFromRepoID converts github.com/owner/repo ids into owner/repo shorthand.
func ownerRepoFromRepoID(repoID string) (string, bool) {
	repoID = strings.TrimSpace(repoID)
	if idx := strings.Index(repoID, "@"); idx >= 0 {
		repoID = strings.TrimSpace(repoID[:idx])
	}
	if !strings.HasPrefix(repoID, "github.com/") {
		return "", false
	}
	path := strings.TrimPrefix(repoID, "github.com/")
	parts := strings.Split(path, "/")
	if len(parts) < 2 {
		return "", false
	}
	owner := strings.TrimSpace(parts[0])
	repo := strings.TrimSpace(parts[1])
	if owner == "" || repo == "" {
		return "", false
	}
	return owner + "/" + repo, true
}

// listRepoVersionOptions parses semver tags into picker rows with commit metadata.
func listRepoVersionOptions(ctx context.Context, repoRoot string, limit int) ([]tui.RepoVersionOption, error) {
	return listRepoVersionOptionsForRef(ctx, repoRoot, "", limit)
}

// listRepoVersionOptionsForRef parses branch-reachable semver tags into picker rows with commit metadata.
func listRepoVersionOptionsForRef(ctx context.Context, repoRoot string, ref string, limit int) ([]tui.RepoVersionOption, error) {
	if limit <= 0 {
		limit = 250
	}
	args := []string{"tag", "--sort=-version:refname", "--list"}
	resolvedRef, err := repoRefForBranch(ctx, repoRoot, ref)
	if err != nil {
		return nil, err
	}
	if resolvedRef = strings.TrimSpace(resolvedRef); resolvedRef != "" {
		args = []string{"tag", "--merged", resolvedRef, "--sort=-version:refname", "--list"}
	}
	tagOutput, err := runGit(ctx, repoRoot, args...)
	if err != nil {
		return nil, err
	}
	options := make([]tui.RepoVersionOption, 0, min(limit, 64))
	for _, raw := range strings.Split(tagOutput, "\n") {
		tag := strings.TrimSpace(raw)
		if tag == "" {
			continue
		}
		if _, ok := parseSemverTag(tag); !ok {
			continue
		}
		commitOutput, err := runGit(ctx, repoRoot, "show", "-s", "--format=%h|%s", tag+"^{commit}")
		if err != nil {
			return nil, err
		}
		hash, subject := parseRefSummary(commitOutput)
		options = append(options, tui.RepoVersionOption{
			Version:     tag,
			Hash:        hash,
			Description: subject,
			Display:     formatRepoOptionDisplay(tag, strings.TrimSpace(hash+" "+subject)),
		})
		if len(options) >= limit {
			break
		}
	}
	return options, nil
}

// gitLatestTagForRef returns the latest reachable git tag for one branch lineage, if available.
func gitLatestTagForRef(ctx context.Context, repoRoot string, ref string) (string, error) {
	resolvedRef, err := repoRefForBranch(ctx, repoRoot, ref)
	if err != nil {
		return "", err
	}
	resolvedRef = strings.TrimSpace(resolvedRef)
	if resolvedRef == "" {
		return gitLatestTag(ctx, repoRoot)
	}
	tag, err := runGit(ctx, repoRoot, "describe", "--tags", "--abbrev=0", resolvedRef)
	if err == nil && strings.TrimSpace(tag) != "" {
		return strings.TrimSpace(tag), nil
	}
	listing, listErr := runGit(ctx, repoRoot, "tag", "--merged", resolvedRef, "--list", "--sort=-v:refname")
	if listErr != nil {
		return "", nil
	}
	for _, line := range strings.Split(listing, "\n") {
		line = strings.TrimSpace(line)
		if line != "" {
			return line, nil
		}
	}
	return "", nil
}

// gitLatestSemverTagForRef returns the latest semver tag reachable from one branch lineage.
func gitLatestSemverTagForRef(ctx context.Context, repoRoot string, ref string) (string, error) {
	resolvedRef, err := repoRefForBranch(ctx, repoRoot, ref)
	if err != nil {
		return "", err
	}
	resolvedRef = strings.TrimSpace(resolvedRef)
	if resolvedRef == "" {
		return gitLatestSemverTag(ctx, repoRoot)
	}
	listing, err := runGit(ctx, repoRoot, "tag", "--merged", resolvedRef, "--list")
	if err != nil {
		return "", err
	}
	return latestSemverTagFromList(strings.Split(listing, "\n")), nil
}

// gitLatestStableSemverTagForRef returns the latest stable semver tag reachable from one branch lineage.
func gitLatestStableSemverTagForRef(ctx context.Context, repoRoot string, ref string) (string, error) {
	resolvedRef, err := repoRefForBranch(ctx, repoRoot, ref)
	if err != nil {
		return "", err
	}
	resolvedRef = strings.TrimSpace(resolvedRef)
	if resolvedRef == "" {
		return gitLatestStableSemverTagForRepoID(ctx, repoRoot, "")
	}
	listing, err := runGit(ctx, repoRoot, "tag", "--merged", resolvedRef, "--list")
	if err != nil {
		return "", err
	}
	return latestStableSemverTagForRepoIDFromList(strings.Split(listing, "\n"), ""), nil
}

// resolveRepoVersionHeadRelation compares the selected branch head against the current package version.
func resolveRepoVersionHeadRelation(ctx context.Context, repoRoot string, branch string, currentPackageVersion string) (tui.RepoVersionHeadRelation, int, int, error) {
	currentPackageVersion = strings.TrimSpace(currentPackageVersion)
	if currentPackageVersion == "" {
		return tui.RepoVersionHeadRelationUnknown, 0, 0, nil
	}
	resolvedRef, err := repoRefForBranch(ctx, repoRoot, branch)
	if err != nil {
		return tui.RepoVersionHeadRelationUnknown, 0, 0, err
	}
	counts, err := runGit(ctx, repoRoot, "rev-list", "--left-right", "--count", currentPackageVersion+"..."+resolvedRef)
	if err != nil {
		return tui.RepoVersionHeadRelationUnknown, 0, 0, err
	}
	versionOnly, headOnly, err := parseLeftRightCommitCounts(counts)
	if err != nil {
		return tui.RepoVersionHeadRelationUnknown, 0, 0, err
	}
	switch {
	case versionOnly == 0 && headOnly == 0:
		return tui.RepoVersionHeadRelationSame, 0, 0, nil
	case versionOnly == 0:
		return tui.RepoVersionHeadRelationAhead, headOnly, 0, nil
	case headOnly == 0:
		return tui.RepoVersionHeadRelationBehind, 0, versionOnly, nil
	default:
		return tui.RepoVersionHeadRelationDiverged, headOnly, versionOnly, nil
	}
}

// parseLeftRightCommitCounts parses `git rev-list --left-right --count` output.
func parseLeftRightCommitCounts(value string) (int, int, error) {
	fields := strings.Fields(strings.TrimSpace(value))
	if len(fields) != 2 {
		return 0, 0, fmt.Errorf("parse left-right commit counts: expected 2 fields, got %q", value)
	}
	left, err := strconv.Atoi(fields[0])
	if err != nil {
		return 0, 0, fmt.Errorf("parse left-right commit counts: %w", err)
	}
	right, err := strconv.Atoi(fields[1])
	if err != nil {
		return 0, 0, fmt.Errorf("parse left-right commit counts: %w", err)
	}
	return left, right, nil
}

// buildRepoModuleLatestOptions groups version picker rows by module prefix and keeps the latest semver tag per module.
func buildRepoModuleLatestOptions(versionOptions []tui.RepoVersionOption) []tui.RepoModuleLatestOption {
	type moduleLatestCandidate struct {
		option tui.RepoModuleLatestOption
		parsed semverParts
	}

	candidates := make(map[string]moduleLatestCandidate, len(versionOptions))
	for _, versionOption := range versionOptions {
		parsed, ok := parseSemverTag(versionOption.Version)
		if !ok {
			continue
		}
		module := strings.TrimSpace(parsed.Prefix)
		details := strings.TrimSpace(strings.Join([]string{
			strings.TrimSpace(versionOption.Version),
			strings.TrimSpace(versionOption.Hash),
			strings.TrimSpace(versionOption.Description),
		}, " "))
		candidate := moduleLatestCandidate{
			option: tui.RepoModuleLatestOption{
				Module:      module,
				Version:     strings.TrimSpace(versionOption.Version),
				Hash:        strings.TrimSpace(versionOption.Hash),
				Description: strings.TrimSpace(versionOption.Description),
				Display:     formatRepoOptionDisplay(repoModuleLabel(module), details),
			},
			parsed: parsed,
		}
		existing, ok := candidates[module]
		if !ok {
			candidates[module] = candidate
			continue
		}
		comparison := semverCompare(candidate.parsed, existing.parsed)
		if comparison > 0 || (comparison == 0 && candidate.option.Version > existing.option.Version) {
			candidates[module] = candidate
		}
	}

	moduleKeys := make([]string, 0, len(candidates))
	for module := range candidates {
		moduleKeys = append(moduleKeys, module)
	}
	sort.Slice(moduleKeys, func(left int, right int) bool {
		leftModule := strings.TrimSpace(moduleKeys[left])
		rightModule := strings.TrimSpace(moduleKeys[right])
		if leftModule == "" {
			return rightModule != ""
		}
		if rightModule == "" {
			return false
		}
		return leftModule < rightModule
	})

	options := make([]tui.RepoModuleLatestOption, 0, len(moduleKeys))
	for _, module := range moduleKeys {
		options = append(options, candidates[module].option)
	}
	return options
}

// repoModuleLabel returns the picker label for one module prefix.
func repoModuleLabel(module string) string {
	module = strings.TrimSpace(module)
	if module == "" {
		return "root"
	}
	return module
}

// repoRefForBranch resolves a branch name into a git ref used for branch-scoped history and tag queries.
func repoRefForBranch(ctx context.Context, repoRoot string, branch string) (string, error) {
	branch = strings.TrimSpace(branch)
	if branch == "" || strings.EqualFold(branch, "HEAD") {
		return "HEAD", nil
	}
	if strings.HasPrefix(branch, "refs/") || strings.HasPrefix(branch, "origin/") {
		return branch, nil
	}
	remoteRef := "refs/remotes/origin/" + branch
	if _, err := runGit(ctx, repoRoot, "rev-parse", "--verify", "--quiet", remoteRef); err == nil {
		return "origin/" + branch, nil
	}
	localRef := "refs/heads/" + branch
	if _, err := runGit(ctx, repoRoot, "rev-parse", "--verify", "--quiet", localRef); err == nil {
		return branch, nil
	}
	return "", fmt.Errorf("branch %q was not found in the cloned repo", branch)
}

// repoDefaultBranch resolves the remote default branch, falling back to main.
func repoDefaultBranch(ctx context.Context, repoRoot string) (string, error) {
	headRef, err := runGit(ctx, repoRoot, "symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD")
	if err == nil {
		headRef = strings.TrimSpace(headRef)
		headRef = strings.TrimPrefix(headRef, "origin/")
		if headRef != "" && !strings.EqualFold(headRef, "HEAD") {
			return headRef, nil
		}
	}
	branchOutput, listErr := runGit(ctx, repoRoot, "for-each-ref", "--format=%(refname:short)", "refs/remotes/origin")
	if listErr != nil {
		if err != nil {
			return "", err
		}
		return "", listErr
	}
	for _, raw := range strings.Split(branchOutput, "\n") {
		name := strings.TrimSpace(raw)
		name = strings.TrimPrefix(name, "origin/")
		if name == "" || strings.EqualFold(name, "HEAD") || strings.EqualFold(name, "origin") {
			continue
		}
		if strings.EqualFold(name, "main") {
			return "main", nil
		}
	}
	for _, raw := range strings.Split(branchOutput, "\n") {
		name := strings.TrimSpace(raw)
		name = strings.TrimPrefix(name, "origin/")
		if name == "" || strings.EqualFold(name, "HEAD") || strings.EqualFold(name, "origin") {
			continue
		}
		return name, nil
	}
	return "main", nil
}

// listRepoBranchOptions parses remote branches into picker rows with commit summaries.
func listRepoBranchOptions(ctx context.Context, repoRoot string, limit int, defaultBranch string) ([]tui.RepoBranchOption, error) {
	if limit <= 0 {
		limit = 250
	}
	branchOutput, err := runGit(ctx, repoRoot, "for-each-ref", "--format=%(refname:short)", "refs/remotes/origin")
	if err != nil {
		return nil, err
	}
	defaultBranch = strings.TrimSpace(defaultBranch)
	if defaultBranch == "" {
		defaultBranch = "main"
	}
	options := make([]tui.RepoBranchOption, 0, min(limit, 32))
	seen := map[string]struct{}{}
	appendOption := func(name string, details string) {
		name = strings.TrimSpace(name)
		if name == "" {
			return
		}
		if _, ok := seen[name]; ok {
			return
		}
		seen[name] = struct{}{}
		options = append(options, tui.RepoBranchOption{
			Name:    name,
			Display: formatRepoOptionDisplay(name, details),
		})
	}
	for _, raw := range strings.Split(branchOutput, "\n") {
		name := strings.TrimSpace(raw)
		name = strings.TrimPrefix(name, "origin/")
		if name == "" || strings.EqualFold(name, "HEAD") || strings.EqualFold(name, "origin") {
			continue
		}
		summaryOutput, summaryErr := runGit(ctx, repoRoot, "show", "-s", "--format=%h|%s", "origin/"+name)
		if summaryErr != nil {
			details := ""
			if strings.EqualFold(defaultBranch, name) {
				details = "(default)"
			}
			appendOption(name, details)
			if len(options) >= limit {
				break
			}
			continue
		}
		hash, subject := parseRefSummary(summaryOutput)
		details := strings.TrimSpace(hash + " " + subject)
		if strings.EqualFold(defaultBranch, name) {
			details = strings.TrimSpace("(default) " + details)
		}
		appendOption(name, details)
		if len(options) >= limit {
			break
		}
	}
	appendOption(defaultBranch, "(default)")
	sort.SliceStable(options, func(i, j int) bool {
		leftDefault := strings.EqualFold(options[i].Name, defaultBranch)
		rightDefault := strings.EqualFold(options[j].Name, defaultBranch)
		if leftDefault != rightDefault {
			return leftDefault
		}
		leftName := strings.ToLower(strings.TrimSpace(options[i].Name))
		rightName := strings.ToLower(strings.TrimSpace(options[j].Name))
		if leftName == rightName {
			return options[i].Name < options[j].Name
		}
		return leftName < rightName
	})
	if len(options) > limit {
		options = options[:limit]
	}
	return options, nil
}

// parseRefSummary parses `<hash>|<subject>` output from git show format strings.
func parseRefSummary(value string) (string, string) {
	value = strings.TrimSpace(value)
	if value == "" {
		return "", ""
	}
	parts := strings.SplitN(value, "|", 2)
	hash := strings.TrimSpace(parts[0])
	subject := ""
	if len(parts) == 2 {
		subject = strings.TrimSpace(parts[1])
	}
	return hash, subject
}

// formatRepoOptionDisplay builds a stable picker label with truncation.
func formatRepoOptionDisplay(prefix string, details string) string {
	prefix = strings.TrimSpace(prefix)
	details = strings.TrimSpace(details)
	if details == "" {
		return prefix
	}
	return strings.TrimSpace(prefix + "  " + truncatePickerText(details, 96))
}

// truncatePickerText shortens long picker labels to keep list rows readable.
func truncatePickerText(value string, limit int) string {
	value = strings.TrimSpace(value)
	if limit <= 0 {
		limit = 96
	}
	if len(value) <= limit {
		return value
	}
	if limit <= 3 {
		return value[:limit]
	}
	return strings.TrimSpace(value[:limit-3]) + "..."
}

// explorerMCPServer constructs the MCP helper server used by read-only explorer calls.
func (s *tuiService) explorerMCPServer() (*mcpServer, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	return newMCPServer(s.runner.logger, s.runner.storage, s.runner.config, s.runner.schema, s.runner.options)
}

// decodeExplorerToolResult unmarshals one JSON tool payload from a call result.
func decodeExplorerToolResult(result *mcp.CallToolResult, target any) error {
	if result == nil {
		return fmt.Errorf("mcp tool returned no result")
	}
	if result.IsError {
		return fmt.Errorf("%s", strings.TrimSpace(flattenMCPToolResult(result)))
	}
	raw := strings.TrimSpace(flattenMCPToolResult(result))
	if raw == "" || raw == "_no MCP tool output_" {
		return fmt.Errorf("mcp tool returned no output")
	}
	if err := json.Unmarshal([]byte(raw), target); err != nil {
		return fmt.Errorf("decode mcp tool result: %w", err)
	}
	return nil
}

// searchResultsToTUI maps merged search results into the typed TUI response rows.
func searchResultsToTUI(graphRef string, results []searchResult) []tui.SearchResult {
	if len(results) == 0 {
		return nil
	}
	converted := make([]tui.SearchResult, 0, len(results))
	for _, result := range results {
		converted = append(converted, tui.SearchResult{
			GraphRef:    graphRef,
			ID:          strings.TrimSpace(result.ID),
			NodeType:    strings.TrimSpace(result.NodeType),
			ArtifactRef: strings.TrimSpace(result.ArtifactRef),
			Branch:      strings.TrimSpace(result.Branch),
			ParentID:    strings.TrimSpace(result.ParentID),
			FilePath:    strings.TrimSpace(result.FilePath),
			BlockKind:   strings.TrimSpace(result.BlockKind),
			Summary:     strings.TrimSpace(result.Summary),
			Docstring:   strings.TrimSpace(result.Docstring),
			Metadata: tui.SearchResultMetadata{
				Sources:   cloneSearchSourceCounts(result.Metadata.Sources),
				Ranks:     cloneSearchSourceRanks(result.Metadata.Ranks),
				Score:     result.Metadata.Score,
				TotalHits: result.Metadata.TotalHits,
			},
		})
	}
	return converted
}

// cloneSearchSourceCounts copies the search source count map for TUI responses.
func cloneSearchSourceCounts(values map[string]int) map[string]int {
	if len(values) == 0 {
		return nil
	}
	cloned := make(map[string]int, len(values))
	for key, value := range values {
		cloned[key] = value
	}
	return cloned
}

// cloneSearchSourceRanks copies the search source rank map for TUI responses.
func cloneSearchSourceRanks(values map[string]int) map[string]int {
	if len(values) == 0 {
		return nil
	}
	cloned := make(map[string]int, len(values))
	for key, value := range values {
		cloned[key] = value
	}
	return cloned
}

// artifactListItemsToTUI maps artifact rows into the typed TUI response rows.
func artifactListItemsToTUI(graphRef string, items []repoListItem) []tui.ArtifactListItem {
	if len(items) == 0 {
		return nil
	}
	converted := make([]tui.ArtifactListItem, 0, len(items))
	for _, item := range items {
		converted = append(converted, tui.ArtifactListItem{
			GraphRef:         graphRef,
			ArtifactRef:      strings.TrimSpace(item.ArtifactRef),
			Branch:           strings.TrimSpace(item.Branch),
			CurrentSnapshot:  item.CurrentSnapshot,
			IngestSnapshot:   item.IngestSnapshot,
			LatestTag:        strings.TrimSpace(item.LatestTag),
			LatestRelease:    strings.TrimSpace(item.LatestRelease),
			EnrichmentMode:   strings.TrimSpace(item.EnrichmentMode),
			EnrichmentStatus: strings.TrimSpace(item.EnrichmentStatus),
			SummaryAvailable: item.SummaryAvailable,
			ProcessedAt:      strings.TrimSpace(item.ProcessedAt),
			Source:           strings.TrimSpace(item.Source),
		})
	}
	return converted
}

// referenceItemToTUI maps a flattened references row into the typed TUI response.
func referenceItemToTUI(item referenceItem) tui.ReferenceItem {
	return tui.ReferenceItem{
		ID:          strings.TrimSpace(item.ID),
		ArtifactRef: strings.TrimSpace(item.ArtifactRef),
		Branch:      strings.TrimSpace(item.Branch),
		SourceID:    strings.TrimSpace(item.SourceID),
		ParentID:    strings.TrimSpace(item.ParentID),
		FilePath:    strings.TrimSpace(item.FilePath),
		BlockKind:   strings.TrimSpace(item.BlockKind),
	}
}

// referenceRootToTUI maps the root refs node into the typed TUI response.
func referenceRootToTUI(item *referenceItem) *tui.ReferencesRoot {
	if item == nil {
		return nil
	}
	root := referenceItemToTUI(*item)
	return &tui.ReferencesRoot{
		ID:          root.ID,
		ArtifactRef: root.ArtifactRef,
		Branch:      root.Branch,
		SourceID:    root.SourceID,
		ParentID:    root.ParentID,
		FilePath:    root.FilePath,
		BlockKind:   root.BlockKind,
	}
}

// graphNavItemToTUI maps a flattened graph nav row into the typed TUI response.
func graphNavItemToTUI(item graphNavItem) tui.GraphNavItem {
	return tui.GraphNavItem{
		ID:          strings.TrimSpace(item.ID),
		ArtifactRef: strings.TrimSpace(item.ArtifactRef),
		Branch:      strings.TrimSpace(item.Branch),
		ParentID:    strings.TrimSpace(item.ParentID),
		FilePath:    strings.TrimSpace(item.FilePath),
		BlockKind:   strings.TrimSpace(item.BlockKind),
	}
}

// invokeExplorerTool executes one MCP explorer handler with typed arguments.
func invokeExplorerTool(
	ctx context.Context,
	name string,
	arguments map[string]any,
	handler func(context.Context, mcp.CallToolRequest) (*mcp.CallToolResult, error),
) (*mcp.CallToolResult, error) {
	if handler == nil {
		return nil, fmt.Errorf("mcp handler is nil")
	}
	return handler(ctx, mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Name:      name,
			Arguments: arguments,
		},
	})
}

// wrapExplorerError logs one explorer failure with structured context and returns a wrapped error.
func (s *tuiService) wrapExplorerError(operation string, err error, keyvals ...any) error {
	if err == nil {
		return nil
	}
	fields := append([]any{}, keyvals...)
	fields = append(fields, "err", err)
	s.logWarn("tui explorer "+strings.TrimSpace(operation)+" failed", fields...)
	return fmt.Errorf("explorer %s: %w", strings.TrimSpace(operation), err)
}

// appendUniqueStrings appends unique, trimmed strings in first-seen order.
func appendUniqueStrings(values []string, next []string) []string {
	seen := map[string]struct{}{}
	for _, value := range values {
		value = strings.TrimSpace(value)
		if value == "" {
			continue
		}
		seen[value] = struct{}{}
	}
	for _, value := range next {
		value = strings.TrimSpace(value)
		if value == "" {
			continue
		}
		if _, ok := seen[value]; ok {
			continue
		}
		seen[value] = struct{}{}
		values = append(values, value)
	}
	return values
}

// singleExplorerGraphRef resolves exactly one graph ref for single-target explorer requests.
func singleExplorerGraphRef(graphRefs []string, defaultGraph string) (string, error) {
	refs := normalizedGraphRefs(graphRefs, defaultGraph)
	if len(refs) == 0 {
		return "", fmt.Errorf("no graph refs available")
	}
	if len(refs) > 1 {
		return "", fmt.Errorf("multiple graph refs are not supported for this operation")
	}
	return refs[0], nil
}

// SearchGraph runs a phrase-first graph search across the selected scope.
func (s *tuiService) SearchGraph(ctx context.Context, req tui.SearchRequest) (tui.SearchResponse, error) {
	if s == nil || s.runner == nil {
		return tui.SearchResponse{}, fmt.Errorf("tui service is not initialized")
	}
	s.logInfo(
		"tui explorer search requested",
		"graph_refs", req.GraphRefs,
		"artifact_ref", req.ArtifactRef,
		"branch", req.Branch,
		"query_len", len(strings.TrimSpace(req.Query)),
		"limit", req.Limit,
		"search_types", req.SearchTypes,
	)
	server, err := s.explorerMCPServer()
	if err != nil {
		return tui.SearchResponse{}, s.wrapExplorerError("search", err, "graph_refs", req.GraphRefs)
	}
	graphRefs := normalizedGraphRefs(req.GraphRefs, s.runner.config.MCP.DefaultGraph)
	if len(graphRefs) == 0 {
		return tui.SearchResponse{}, s.wrapExplorerError("search", fmt.Errorf("no graph refs available"), "graph_refs", req.GraphRefs)
	}
	limit, err := normalizeLimit(req.Limit, 10, 50)
	if err != nil {
		return tui.SearchResponse{}, s.wrapExplorerError("search", err, "graph_refs", graphRefs, "limit", req.Limit)
	}
	searchTypes, err := normalizeSearchTypes(req.SearchTypes, req.Query, req.QueryText, req.Vector)
	if err != nil {
		return tui.SearchResponse{}, s.wrapExplorerError("search", err, "graph_refs", graphRefs, "search_types", req.SearchTypes)
	}
	nodeType := normalizeNodeType(req.NodeType, "block")
	vectorField := ""
	if containsString(searchTypes, string(searchSourceVector)) {
		vectorField = normalizeEmbeddingField(req.Field)
		if vectorField == "" {
			return tui.SearchResponse{}, s.wrapExplorerError("search", fmt.Errorf("field must be summary, content, or docstring"), "graph_refs", graphRefs, "field", req.Field)
		}
	}
	repoRef, err := parseScopedRepoRef(req.ArtifactRef, req.Branch)
	if err != nil {
		return tui.SearchResponse{}, s.wrapExplorerError("search", err, "graph_refs", graphRefs, "artifact_ref", req.ArtifactRef, "branch", req.Branch)
	}
	response := tui.SearchResponse{
		GraphRefs: append([]string{}, graphRefs...),
		Search: tui.SearchResponseMeta{
			GraphRefs:     append([]string{}, graphRefs...),
			Sources:       append([]string{}, searchTypes...),
			Limit:         limit,
			NodeType:      nodeType,
			ArtifactRef:   strings.TrimSpace(repoRef.ArtifactID),
			Branch:        strings.TrimSpace(repoRef.Branch),
			KeywordFields: nil,
			VectorField:   vectorField,
		},
		Responses: map[string]json.RawMessage{},
	}
	var keywordFields []string
	for _, graphRef := range graphRefs {
		graphRef = strings.TrimSpace(graphRef)
		if graphRef == "" {
			continue
		}
		args := map[string]any{
			"graph_ref":       graphRef,
			"query":           strings.TrimSpace(req.Query),
			"fields":          append([]string{}, req.Fields...),
			"field":           strings.TrimSpace(req.Field),
			"query_text":      strings.TrimSpace(req.QueryText),
			"embedding_model": strings.TrimSpace(req.EmbeddingModel),
			"node_type":       strings.TrimSpace(nodeType),
			"limit":           limit,
			"search_types":    append([]string{}, searchTypes...),
		}
		if strings.TrimSpace(repoRef.ArtifactID) != "" {
			args["artifact_ref"] = strings.TrimSpace(repoRef.ArtifactID)
		}
		if strings.TrimSpace(repoRef.Branch) != "" {
			args["branch"] = strings.TrimSpace(repoRef.Branch)
		}
		if len(req.Vector) > 0 {
			args["vector"] = append([]float32{}, req.Vector...)
		}
		callResult, callErr := invokeExplorerTool(ctx, "hylla.search", args, server.handleSearch)
		if callErr != nil {
			return tui.SearchResponse{}, s.wrapExplorerError("search", callErr, "graph_ref", graphRef, "artifact_ref", repoRef.ArtifactID, "branch", repoRef.Branch)
		}
		var envelope searchEnvelope
		if err := decodeExplorerToolResult(callResult, &envelope); err != nil {
			return tui.SearchResponse{}, s.wrapExplorerError("search", err, "graph_ref", graphRef, "artifact_ref", repoRef.ArtifactID, "branch", repoRef.Branch)
		}
		if len(envelope.Results) > 0 {
			response.Results = append(response.Results, searchResultsToTUI(graphRef, envelope.Results)...)
		}
		if len(envelope.Response) > 0 && len(graphRefs) == 1 && len(searchTypes) == 1 {
			response.Response = append(json.RawMessage{}, envelope.Response...)
		}
		for source, raw := range envelope.Responses {
			response.Responses[graphRef+"/"+source] = append(json.RawMessage{}, raw...)
		}
		if len(envelope.Responses) == 0 && len(envelope.Response) > 0 {
			response.Responses[graphRef+"/"+strings.Join(searchTypes, ",")] = append(json.RawMessage{}, envelope.Response...)
		}
		response.Search.Deduped += envelope.Search.Deduped
		if len(envelope.Search.KeywordFields) > 0 {
			keywordFields = appendUniqueStrings(keywordFields, envelope.Search.KeywordFields)
		}
		if strings.TrimSpace(response.Search.VectorField) == "" && strings.TrimSpace(envelope.Search.VectorField) != "" {
			response.Search.VectorField = strings.TrimSpace(envelope.Search.VectorField)
		}
		if strings.TrimSpace(response.Search.ArtifactRef) == "" && strings.TrimSpace(envelope.Search.ArtifactRef) != "" {
			response.Search.ArtifactRef = strings.TrimSpace(envelope.Search.ArtifactRef)
		}
		if strings.TrimSpace(response.Search.Branch) == "" && strings.TrimSpace(envelope.Search.Branch) != "" {
			response.Search.Branch = strings.TrimSpace(envelope.Search.Branch)
		}
	}
	response.Search.KeywordFields = append([]string{}, keywordFields...)
	s.logInfo(
		"tui explorer search completed",
		"graph_refs", graphRefs,
		"artifact_ref", response.Search.ArtifactRef,
		"branch", response.Search.Branch,
		"result_count", len(response.Results),
		"deduped", response.Search.Deduped,
		"sources", response.Search.Sources,
	)
	return response, nil
}

// ArtifactList returns a merged artifact index for the selected graph scope.
func (s *tuiService) ArtifactList(ctx context.Context, req tui.ArtifactListRequest) (tui.ArtifactListResponse, error) {
	if s == nil || s.runner == nil {
		return tui.ArtifactListResponse{}, fmt.Errorf("tui service is not initialized")
	}
	s.logInfo("tui explorer artifact list requested", "graph_refs", req.GraphRefs, "limit", req.Limit)
	server, err := s.explorerMCPServer()
	if err != nil {
		return tui.ArtifactListResponse{}, s.wrapExplorerError("artifact list", err, "graph_refs", req.GraphRefs)
	}
	graphRefs := normalizedGraphRefs(req.GraphRefs, s.runner.config.MCP.DefaultGraph)
	if len(graphRefs) == 0 {
		return tui.ArtifactListResponse{}, s.wrapExplorerError("artifact list", fmt.Errorf("no graph refs available"), "graph_refs", req.GraphRefs)
	}
	limit, err := normalizeLimit(req.Limit, 50, 200)
	if err != nil {
		return tui.ArtifactListResponse{}, s.wrapExplorerError("artifact list", err, "graph_refs", graphRefs, "limit", req.Limit)
	}
	response := tui.ArtifactListResponse{
		GraphRefs: append([]string{}, graphRefs...),
		Responses: map[string]json.RawMessage{},
	}
	var merged []tui.ArtifactListItem
	for _, graphRef := range graphRefs {
		callResult, callErr := invokeExplorerTool(ctx, "hylla.artifact.list", map[string]any{
			"graph_ref": graphRef,
			"limit":     limit,
		}, server.handleRepoList)
		if callErr != nil {
			return tui.ArtifactListResponse{}, s.wrapExplorerError("artifact list", callErr, "graph_ref", graphRef, "limit", limit)
		}
		var payload struct {
			GraphRef  string         `json:"graph_ref"`
			Count     int            `json:"count"`
			Source    string         `json:"source"`
			Artifacts []repoListItem `json:"artifacts"`
		}
		if err := decodeExplorerToolResult(callResult, &payload); err != nil {
			return tui.ArtifactListResponse{}, s.wrapExplorerError("artifact list", err, "graph_ref", graphRef, "limit", limit)
		}
		if len(payload.Artifacts) > 0 {
			merged = append(merged, artifactListItemsToTUI(graphRef, payload.Artifacts)...)
		}
		if strings.TrimSpace(payload.Source) != "" {
			if response.Source == "" {
				response.Source = strings.TrimSpace(payload.Source)
			} else if response.Source != strings.TrimSpace(payload.Source) {
				response.Source = ""
			}
		}
		response.Count += payload.Count
		if raw := []byte(flattenMCPToolResult(callResult)); len(raw) > 0 {
			response.Responses[graphRef] = append(json.RawMessage{}, raw...)
		}
	}
	sort.Slice(merged, func(i, j int) bool {
		if merged[i].GraphRef != merged[j].GraphRef {
			return merged[i].GraphRef < merged[j].GraphRef
		}
		if merged[i].ArtifactRef != merged[j].ArtifactRef {
			return merged[i].ArtifactRef < merged[j].ArtifactRef
		}
		return merged[i].Branch < merged[j].Branch
	})
	response.Artifacts = merged
	s.logInfo("tui explorer artifact list completed", "graph_refs", graphRefs, "artifact_count", len(response.Artifacts), "response_count", response.Count)
	return response, nil
}

// ArtifactOverview returns one raw artifact overview payload for a single selected graph.
func (s *tuiService) ArtifactOverview(ctx context.Context, req tui.ArtifactOverviewRequest) (tui.ArtifactOverviewResponse, error) {
	if s == nil || s.runner == nil {
		return tui.ArtifactOverviewResponse{}, fmt.Errorf("tui service is not initialized")
	}
	s.logInfo("tui explorer artifact overview requested", "graph_refs", req.Scope.GraphRefs, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "limit", req.Limit, "include_summary", req.IncludeSummary)
	server, err := s.explorerMCPServer()
	if err != nil {
		return tui.ArtifactOverviewResponse{}, s.wrapExplorerError("artifact overview", err, "graph_refs", req.Scope.GraphRefs, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch)
	}
	graphRef, err := singleExplorerGraphRef(req.Scope.GraphRefs, s.runner.config.MCP.DefaultGraph)
	if err != nil {
		return tui.ArtifactOverviewResponse{}, s.wrapExplorerError("artifact overview", err, "graph_refs", req.Scope.GraphRefs, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch)
	}
	limit, err := normalizeLimit(req.Limit, 10, 50)
	if err != nil {
		return tui.ArtifactOverviewResponse{}, s.wrapExplorerError("artifact overview", err, "graph_ref", graphRef, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "limit", req.Limit)
	}
	callResult, callErr := invokeExplorerTool(ctx, "hylla.artifact.overview", map[string]any{
		"graph_ref":       graphRef,
		"artifact_ref":    strings.TrimSpace(req.Scope.ArtifactRef),
		"branch":          strings.TrimSpace(req.Scope.Branch),
		"limit":           limit,
		"include_summary": req.IncludeSummary,
	}, server.handleRepoOverview)
	if callErr != nil {
		return tui.ArtifactOverviewResponse{}, s.wrapExplorerError("artifact overview", callErr, "graph_ref", graphRef, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch)
	}
	var payload struct {
		GraphRef string          `json:"graph_ref"`
		Response json.RawMessage `json:"response"`
	}
	if err := decodeExplorerToolResult(callResult, &payload); err != nil {
		return tui.ArtifactOverviewResponse{}, s.wrapExplorerError("artifact overview", err, "graph_ref", graphRef, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch)
	}
	response := tui.ArtifactOverviewResponse{
		GraphRef:       strings.TrimSpace(payload.GraphRef),
		ArtifactRef:    strings.TrimSpace(req.Scope.ArtifactRef),
		Branch:         strings.TrimSpace(req.Scope.Branch),
		Limit:          limit,
		IncludeSummary: req.IncludeSummary,
		Response:       append(json.RawMessage{}, payload.Response...),
	}
	s.logInfo("tui explorer artifact overview completed", "graph_ref", response.GraphRef, "artifact_ref", response.ArtifactRef, "branch", response.Branch, "response_bytes", len(response.Response))
	return response, nil
}

// NodeFull returns one raw node expansion payload for a single selected graph.
func (s *tuiService) NodeFull(ctx context.Context, req tui.NodeFullRequest) (tui.NodeFullResponse, error) {
	if s == nil || s.runner == nil {
		return tui.NodeFullResponse{}, fmt.Errorf("tui service is not initialized")
	}
	s.logInfo("tui explorer node full requested", "graph_refs", req.Scope.GraphRefs, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID, "traversal_scope", req.TraversalScope, "limit", req.Limit)
	server, err := s.explorerMCPServer()
	if err != nil {
		return tui.NodeFullResponse{}, s.wrapExplorerError("node full", err, "graph_refs", req.Scope.GraphRefs, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID)
	}
	graphRef, err := singleExplorerGraphRef(req.Scope.GraphRefs, s.runner.config.MCP.DefaultGraph)
	if err != nil {
		return tui.NodeFullResponse{}, s.wrapExplorerError("node full", err, "graph_refs", req.Scope.GraphRefs, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID)
	}
	limit, err := normalizeLimit(req.Limit, 25, 50)
	if err != nil {
		return tui.NodeFullResponse{}, s.wrapExplorerError("node full", err, "graph_ref", graphRef, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID, "limit", req.Limit)
	}
	callResult, callErr := invokeExplorerTool(ctx, "hylla.node.full", map[string]any{
		"graph_ref":       graphRef,
		"artifact_ref":    strings.TrimSpace(req.Scope.ArtifactRef),
		"branch":          strings.TrimSpace(req.Scope.Branch),
		"node_id":         strings.TrimSpace(req.NodeID),
		"traversal_scope": strings.TrimSpace(req.TraversalScope),
		"limit":           limit,
	}, server.handleNodeFull)
	if callErr != nil {
		return tui.NodeFullResponse{}, s.wrapExplorerError("node full", callErr, "graph_ref", graphRef, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID)
	}
	var payload struct {
		GraphRef string          `json:"graph_ref"`
		Response json.RawMessage `json:"response"`
	}
	if err := decodeExplorerToolResult(callResult, &payload); err != nil {
		return tui.NodeFullResponse{}, s.wrapExplorerError("node full", err, "graph_ref", graphRef, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID)
	}
	response := tui.NodeFullResponse{
		GraphRef:       strings.TrimSpace(payload.GraphRef),
		ArtifactRef:    strings.TrimSpace(req.Scope.ArtifactRef),
		Branch:         strings.TrimSpace(req.Scope.Branch),
		NodeID:         strings.TrimSpace(req.NodeID),
		TraversalScope: strings.TrimSpace(req.TraversalScope),
		Limit:          limit,
		Response:       append(json.RawMessage{}, payload.Response...),
	}
	s.logInfo("tui explorer node full completed", "graph_ref", response.GraphRef, "artifact_ref", response.ArtifactRef, "branch", response.Branch, "node_id", response.NodeID, "response_bytes", len(response.Response))
	return response, nil
}

// RefsFind returns one flattened reference traversal for a single selected graph.
func (s *tuiService) RefsFind(ctx context.Context, req tui.RefsFindRequest) (tui.RefsFindResponse, error) {
	if s == nil || s.runner == nil {
		return tui.RefsFindResponse{}, fmt.Errorf("tui service is not initialized")
	}
	s.logInfo("tui explorer refs requested", "graph_refs", req.Scope.GraphRefs, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID, "node_type", req.NodeType, "direction", req.Direction, "traversal_scope", req.TraversalScope, "limit", req.Limit)
	server, err := s.explorerMCPServer()
	if err != nil {
		return tui.RefsFindResponse{}, s.wrapExplorerError("refs", err, "graph_refs", req.Scope.GraphRefs, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID)
	}
	graphRef, err := singleExplorerGraphRef(req.Scope.GraphRefs, s.runner.config.MCP.DefaultGraph)
	if err != nil {
		return tui.RefsFindResponse{}, s.wrapExplorerError("refs", err, "graph_refs", req.Scope.GraphRefs, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID)
	}
	limit, err := normalizeLimit(req.Limit, 20, 50)
	if err != nil {
		return tui.RefsFindResponse{}, s.wrapExplorerError("refs", err, "graph_ref", graphRef, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID, "limit", req.Limit)
	}
	callResult, callErr := invokeExplorerTool(ctx, "hylla.refs.find", map[string]any{
		"graph_ref":       graphRef,
		"artifact_ref":    strings.TrimSpace(req.Scope.ArtifactRef),
		"branch":          strings.TrimSpace(req.Scope.Branch),
		"node_id":         strings.TrimSpace(req.NodeID),
		"node_type":       strings.TrimSpace(req.NodeType),
		"direction":       strings.TrimSpace(req.Direction),
		"traversal_scope": strings.TrimSpace(req.TraversalScope),
		"limit":           limit,
	}, server.handleFindReferences)
	if callErr != nil {
		return tui.RefsFindResponse{}, s.wrapExplorerError("refs", callErr, "graph_ref", graphRef, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID, "direction", req.Direction)
	}
	var payload struct {
		GraphRef string           `json:"graph_ref"`
		Root     *referenceItem   `json:"root"`
		Results  []referenceItem  `json:"results"`
		Dedupe   referencesDedupe `json:"dedupe"`
		Response json.RawMessage  `json:"response"`
	}
	if err := decodeExplorerToolResult(callResult, &payload); err != nil {
		return tui.RefsFindResponse{}, s.wrapExplorerError("refs", err, "graph_ref", graphRef, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID, "direction", req.Direction)
	}
	results := make([]tui.ReferenceItem, 0, len(payload.Results))
	for _, item := range payload.Results {
		results = append(results, referenceItemToTUI(item))
	}
	response := tui.RefsFindResponse{
		GraphRef:    strings.TrimSpace(payload.GraphRef),
		ArtifactRef: strings.TrimSpace(req.Scope.ArtifactRef),
		Branch:      strings.TrimSpace(req.Scope.Branch),
		NodeID:      strings.TrimSpace(req.NodeID),
		Root:        referenceRootToTUI(payload.Root),
		Results:     results,
		Dedupe: tui.ReferencesDedupe{
			Total:      payload.Dedupe.Total,
			Unique:     payload.Dedupe.Unique,
			Duplicates: payload.Dedupe.Duplicates,
		},
		Response: append(json.RawMessage{}, payload.Response...),
	}
	s.logInfo("tui explorer refs completed", "graph_ref", response.GraphRef, "artifact_ref", response.ArtifactRef, "branch", response.Branch, "node_id", response.NodeID, "result_count", len(response.Results), "deduped_unique", response.Dedupe.Unique)
	return response, nil
}

// GraphNav returns one flattened graph traversal for a single selected graph.
func (s *tuiService) GraphNav(ctx context.Context, req tui.GraphNavRequest) (tui.GraphNavResponse, error) {
	if s == nil || s.runner == nil {
		return tui.GraphNavResponse{}, fmt.Errorf("tui service is not initialized")
	}
	s.logInfo("tui explorer graph nav requested", "graph_refs", req.Scope.GraphRefs, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID, "edge", req.Edge, "direction", req.Direction, "traversal_scope", req.TraversalScope, "depth", req.Depth, "limit", req.Limit)
	server, err := s.explorerMCPServer()
	if err != nil {
		return tui.GraphNavResponse{}, s.wrapExplorerError("graph nav", err, "graph_refs", req.Scope.GraphRefs, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID, "edge", req.Edge)
	}
	graphRef, err := singleExplorerGraphRef(req.Scope.GraphRefs, s.runner.config.MCP.DefaultGraph)
	if err != nil {
		return tui.GraphNavResponse{}, s.wrapExplorerError("graph nav", err, "graph_refs", req.Scope.GraphRefs, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID, "edge", req.Edge)
	}
	limit, err := normalizeLimit(req.Limit, 1, 50)
	if err != nil {
		return tui.GraphNavResponse{}, s.wrapExplorerError("graph nav", err, "graph_ref", graphRef, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID, "edge", req.Edge, "limit", req.Limit)
	}
	depth, err := normalizeLimit(req.Depth, 1, server.guard.maxRecurseDepth)
	if err != nil {
		return tui.GraphNavResponse{}, s.wrapExplorerError("graph nav", err, "graph_ref", graphRef, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID, "edge", req.Edge, "depth", req.Depth)
	}
	callResult, callErr := invokeExplorerTool(ctx, "hylla.graph.nav", map[string]any{
		"graph_ref":       graphRef,
		"artifact_ref":    strings.TrimSpace(req.Scope.ArtifactRef),
		"branch":          strings.TrimSpace(req.Scope.Branch),
		"node_id":         strings.TrimSpace(req.NodeID),
		"edge":            strings.TrimSpace(req.Edge),
		"direction":       strings.TrimSpace(req.Direction),
		"traversal_scope": strings.TrimSpace(req.TraversalScope),
		"depth":           depth,
		"limit":           limit,
	}, server.handleGraphNav)
	if callErr != nil {
		return tui.GraphNavResponse{}, s.wrapExplorerError("graph nav", callErr, "graph_ref", graphRef, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID, "edge", req.Edge, "direction", req.Direction)
	}
	var payload struct {
		GraphRef string          `json:"graph_ref"`
		Results  []graphNavItem  `json:"results"`
		Dedupe   graphNavDedupe  `json:"dedupe"`
		Response json.RawMessage `json:"response"`
	}
	if err := decodeExplorerToolResult(callResult, &payload); err != nil {
		return tui.GraphNavResponse{}, s.wrapExplorerError("graph nav", err, "graph_ref", graphRef, "artifact_ref", req.Scope.ArtifactRef, "branch", req.Scope.Branch, "node_id", req.NodeID, "edge", req.Edge, "direction", req.Direction)
	}
	results := make([]tui.GraphNavItem, 0, len(payload.Results))
	for _, item := range payload.Results {
		results = append(results, graphNavItemToTUI(item))
	}
	response := tui.GraphNavResponse{
		GraphRef:       strings.TrimSpace(payload.GraphRef),
		ArtifactRef:    strings.TrimSpace(req.Scope.ArtifactRef),
		Branch:         strings.TrimSpace(req.Scope.Branch),
		NodeID:         strings.TrimSpace(req.NodeID),
		Edge:           strings.TrimSpace(req.Edge),
		Direction:      strings.TrimSpace(req.Direction),
		TraversalScope: strings.TrimSpace(req.TraversalScope),
		Depth:          depth,
		Limit:          limit,
		Results:        results,
		Dedupe: tui.GraphNavDedupe{
			Total:      payload.Dedupe.Total,
			Unique:     payload.Dedupe.Unique,
			Duplicates: payload.Dedupe.Duplicates,
		},
		Response: append(json.RawMessage{}, payload.Response...),
	}
	s.logInfo("tui explorer graph nav completed", "graph_ref", response.GraphRef, "artifact_ref", response.ArtifactRef, "branch", response.Branch, "node_id", response.NodeID, "edge", response.Edge, "direction", response.Direction, "result_count", len(response.Results), "deduped_unique", response.Dedupe.Unique)
	return response, nil
}

// SearchContext runs a keyword-only search for chat context.
func (s *tuiService) SearchContext(ctx context.Context, req tui.SearchRequest) ([]tui.SearchResult, error) {
	response, err := s.SearchGraph(ctx, req)
	if err != nil {
		return nil, err
	}
	return response.Results, nil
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
	repoDir := strings.TrimSpace(plan.SourceDir)
	repoURL := strings.TrimSpace(plan.SourceURL)
	if repoDir != "" && repoURL != "" {
		repoDir = ""
	}
	options := inspectOptions{
		SourceDir:      repoDir,
		SourceURL:      repoURL,
		Branch:         strings.TrimSpace(plan.Branch),
		GraphRef:       strings.TrimSpace(plan.GraphRef),
		DgraphAddr:     strings.TrimSpace(plan.DgraphAddr),
		EnrichmentMode: strings.TrimSpace(plan.EnrichmentMode),
		Ref:            strings.TrimSpace(plan.Ref),
		Version:        strings.TrimSpace(plan.Version),
		RunID:          strings.TrimSpace(plan.RunID),
	}
	if plan.AdvancedSet {
		options.ArtifactID = strings.TrimSpace(plan.Advanced.ArtifactID)
		if branch := strings.TrimSpace(plan.Advanced.Branch); branch != "" {
			options.Branch = branch
		}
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
