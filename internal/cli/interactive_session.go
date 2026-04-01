// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"strings"
	"time"

	"github.com/charmbracelet/huh"
	mcpserver "github.com/mark3labs/mcp-go/server"
	"github.com/muesli/termenv"

	"github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/ports"
)

const (
	// mcpShutdownTimeout bounds MCP shutdown so stop actions cannot hang forever.
	mcpShutdownTimeout = 5 * time.Second
)

// interactiveSession tracks interactive state across menu actions.
type interactiveSession struct {
	runner       *Runner        // runner executes CLI actions.
	mcpServers   []*mcpInstance // mcpServers holds running MCP servers started in-session.
	nextServerID int            // nextServerID increments for new MCP servers.
}

// newInteractiveSession builds an interactive session for the runner.
func newInteractiveSession(runner *Runner) *interactiveSession {
	return &interactiveSession{runner: runner}
}

// runInspect executes the inspect flow with CLI args.
func (s *interactiveSession) runInspect(ctx context.Context, args []string) error {
	if s == nil || s.runner == nil {
		return fmt.Errorf("interactive session is not initialized")
	}
	return s.runner.runInspect(ctx, args)
}

// runMCP starts an MCP server and launches the log view.
func (s *interactiveSession) runMCP(ctx context.Context, args []string) error {
	if s == nil || s.runner == nil {
		return fmt.Errorf("interactive session is not initialized")
	}
	options, err := parseMCPArgs(args)
	if err != nil {
		return err
	}
	instance, err := s.startMCPServer(ctx, options)
	if err != nil {
		return err
	}
	return s.showMCPLogs(ctx, instance)
}

// runDgraphStart starts a Dgraph Docker container.
func (s *interactiveSession) runDgraphStart(ctx context.Context, options dgraphStartOptions) error {
	if s == nil || s.runner == nil {
		return fmt.Errorf("interactive session is not initialized")
	}
	return s.runner.runDgraphStart(ctx, options)
}

// runStatusView renders the interactive status screen.
func (s *interactiveSession) runStatusView(ctx context.Context) error {
	if s == nil || s.runner == nil {
		return fmt.Errorf("interactive session is not initialized")
	}
	return s.showStatus(ctx)
}

// runLLMConfig prints the resolved LLM configuration.
func (s *interactiveSession) runLLMConfig(ctx context.Context) error {
	if s == nil || s.runner == nil {
		return fmt.Errorf("interactive session is not initialized")
	}
	return s.runner.runLLMConfig(ctx)
}

// stopAllMCP stops all MCP servers started in this session.
func (s *interactiveSession) stopAllMCP(ctx context.Context) {
	if s == nil {
		return
	}
	shutdownCtx, cancel := mcpShutdownContext(ctx)
	defer cancel()
	for _, instance := range s.mcpServers {
		if instance == nil {
			continue
		}
		_ = instance.stop(shutdownCtx)
	}
}

// startMCPServer starts an MCP server instance in the background.
func (s *interactiveSession) startMCPServer(ctx context.Context, options mcpOptions) (*mcpInstance, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("interactive session is not initialized")
	}
	s.nextServerID++
	instanceID := fmt.Sprintf("mcp-%02d", s.nextServerID)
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
	log.Info("interactive mcp start requested", "listen_addr", options.ListenAddr, "endpoint", options.EndpointPath, "graph_refs", options.GraphRefs)
	runtime, err := s.runner.buildMCPRuntime(ctx, options, log)
	if err != nil {
		if logCloser != nil {
			_ = logCloser.Close()
		}
		return nil, err
	}
	if err := ensureTCPAddrAvailable(runtime.listenAddr); err != nil {
		if logCloser != nil {
			_ = logCloser.Close()
		}
		return nil, err
	}
	errCh := make(chan error, 1)
	go func() {
		errCh <- runtime.httpServer.Start(runtime.listenAddr)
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
	s.mcpServers = append(s.mcpServers, instance)
	return instance, nil
}

// showMCPLogs renders the log view for an MCP server.
func (s *interactiveSession) showMCPLogs(ctx context.Context, instance *mcpInstance) error {
	if instance == nil {
		return fmt.Errorf("mcp instance is nil")
	}
	view := newMCPLogView(instance)
	result, err := view.Run()
	if err != nil {
		return err
	}
	switch result {
	case logViewStop:
		return instance.stop(ctx)
	case logViewExit:
		return huh.ErrUserAborted
	default:
		return nil
	}
}

// mcpInstance tracks a running MCP server instance.
type mcpInstance struct {
	ID         string                          // ID identifies the instance in interactive mode.
	Managed    bool                            // Managed reports whether this process owns the MCP server lifecycle.
	Options    mcpOptions                      // Options are the MCP server options used at start.
	ListenAddr string                          // ListenAddr is the listening address.
	Endpoint   string                          // Endpoint is the MCP endpoint path.
	StartedAt  time.Time                       // StartedAt is when the server started.
	Logs       logSource                       // Logs captures server output.
	PID        int                             // PID records the owning process for runtime metadata.
	StatusHint string                          // StatusHint stores externally reported lifecycle status.
	attachMCP  interface{ Close() error }      // attachMCP holds one optional attached MCP notification client.
	attachStop context.CancelFunc              // attachStop cancels one attached MCP notification loop.
	logger     ports.Logger                    // logger emits log output.
	logCloser  io.Closer                       // logCloser closes optional file log output.
	errCh      chan error                      // errCh captures server exit errors.
	server     *mcpserver.StreamableHTTPServer // server handles shutdown.
	stopOnce   bool                            // stopOnce guards stop calls.
	stopErr    error                           // stopErr captures stop errors.
}

// status returns the current status string for the MCP instance.
func (m *mcpInstance) status() string {
	if m == nil {
		return "unknown"
	}
	if m.isExternallyManaged() {
		status := strings.TrimSpace(strings.ToLower(m.StatusHint))
		if status == "" {
			return "running"
		}
		return status
	}
	if m.isStopped() {
		if m.stopErr != nil {
			return "error"
		}
		return "stopped"
	}
	return "running"
}

// isStopped reports whether the server has stopped.
func (m *mcpInstance) isStopped() bool {
	if m == nil {
		return true
	}
	if m.isExternallyManaged() {
		status := strings.TrimSpace(strings.ToLower(m.StatusHint))
		return status == "stopped" || status == "error"
	}
	select {
	case err := <-m.errCh:
		if err != nil && !errors.Is(err, context.Canceled) && !errors.Is(err, http.ErrServerClosed) {
			m.stopErr = err
		}
		m.stopOnce = true
		m.closeLogOutput()
		return true
	default:
		return m.stopOnce
	}
}

// stop shuts down the MCP server.
func (m *mcpInstance) stop(ctx context.Context) error {
	if m == nil {
		return nil
	}
	if m.isExternallyManaged() {
		return fmt.Errorf("mcp instance %q is externally managed; stop it from its owning process", strings.TrimSpace(m.ID))
	}
	if m.stopOnce {
		m.closeLogOutput()
		return m.stopErr
	}
	if m.server == nil {
		m.stopOnce = true
		m.closeLogOutput()
		return nil
	}
	shutdownCtx, cancel := mcpShutdownContext(ctx)
	defer cancel()
	if err := m.server.Shutdown(shutdownCtx); err != nil && !errors.Is(err, http.ErrServerClosed) {
		m.stopErr = err
		// Keep the instance running when shutdown times out so callers can retry.
		if errors.Is(err, context.DeadlineExceeded) || errors.Is(err, context.Canceled) {
			return m.stopErr
		}
		return m.stopErr
	}
	m.stopOnce = true
	m.stopErr = nil
	m.closeLogOutput()
	return m.stopErr
}

// isExternallyManaged reports whether this instance is attached to another process.
func (m *mcpInstance) isExternallyManaged() bool {
	if m == nil || m.Managed {
		return false
	}
	return m.PID > 0 || strings.TrimSpace(m.StatusHint) != ""
}

// mcpShutdownContext returns a bounded context for MCP server shutdown.
func mcpShutdownContext(ctx context.Context) (context.Context, context.CancelFunc) {
	if ctx == nil || ctx.Err() != nil {
		return context.WithTimeout(context.Background(), mcpShutdownTimeout)
	}
	if _, hasDeadline := ctx.Deadline(); hasDeadline {
		return ctx, func() {}
	}
	return context.WithTimeout(ctx, mcpShutdownTimeout)
}

// closeLogOutput closes optional file-backed log output.
func (m *mcpInstance) closeLogOutput() {
	if m == nil || m.logCloser == nil {
		return
	}
	_ = m.logCloser.Close()
	m.logCloser = nil
}

// closeAttachedMCPClient closes one optional attached MCP notification client.
func (m *mcpInstance) closeAttachedMCPClient() {
	if m == nil {
		return
	}
	if m.attachStop != nil {
		m.attachStop()
		m.attachStop = nil
	}
	if m.attachMCP != nil {
		_ = m.attachMCP.Close()
		m.attachMCP = nil
	}
}
