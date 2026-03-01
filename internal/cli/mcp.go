// Package cli wires CLI commands to application services.
package cli

import (
	"bytes"
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"net/http"
	"os"
	"strings"
	"time"

	mcp "github.com/mark3labs/mcp-go/mcp"
	mcpserver "github.com/mark3labs/mcp-go/server"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// mcpOptions captures configuration for the MCP subcommand.
type mcpOptions struct {
	Transport    string             // Transport selects the MCP transport (streamablehttp).
	ListenAddr   string             // ListenAddr is the HTTP listen address for Streamable HTTP.
	EndpointPath string             // EndpointPath is the HTTP path for the MCP endpoint.
	DefaultGraph string             // DefaultGraph overrides the configured default graph.
	GraphRefs    []string           // GraphRefs restrict the graphs served by MCP.
	DgraphStart  dgraphStartOptions // DgraphStart configures Docker startup overrides.
}

// runMCP starts the MCP server for the current process.
func (r *Runner) runMCP(ctx context.Context, args []string) error {
	if r == nil {
		return fmt.Errorf("runner is nil")
	}
	options, err := parseMCPArgs(args)
	if err != nil {
		return err
	}
	runtime, err := r.buildMCPRuntime(ctx, options, r.logger)
	if err != nil {
		return err
	}
	if err := ensureTCPAddrAvailable(runtime.listenAddr); err != nil {
		return err
	}
	registryPath, pathErr := mcpRuntimeRegistryPathForConfig(r.config)
	if pathErr != nil {
		if r.logger != nil {
			r.logger.Warn("mcp runtime registry path resolution failed", "err", pathErr)
		}
	}
	registryKey := mcpRuntimeRegistryKey(runtime.listenAddr, runtime.endpoint)
	if strings.TrimSpace(registryPath) != "" {
		startedAt := time.Now().UTC()
		entry := mcpRuntimeRegistryInstance{
			ID:         fmt.Sprintf("mcp-cli-%d", os.Getpid()),
			PID:        os.Getpid(),
			ListenAddr: normalizedMCPListenAddr(runtime.listenAddr),
			Endpoint:   normalizedMCPEndpoint(runtime.endpoint),
			BaseURL:    mcpBaseURL(runtime.listenAddr, runtime.endpoint),
			GraphRefs:  append([]string{}, dedupeStringList(options.GraphRefs)...),
			Status:     "running",
			StartedAt:  startedAt,
		}
		if err := upsertMCPRuntimeRegistryEntry(registryPath, registryKey, entry); err != nil && r.logger != nil {
			r.logger.Warn("mcp runtime registry running-state write failed", "err", err, "path", registryPath, "key", registryKey)
		} else {
			defer func() {
				if stopErr := markMCPRuntimeRegistryStopped(registryPath, registryKey, os.Getpid()); stopErr != nil && r.logger != nil {
					r.logger.Warn("mcp runtime registry stop-state write failed", "err", stopErr, "path", registryPath, "key", registryKey)
				}
			}()
		}
	}
	return runtime.httpServer.Start(runtime.listenAddr)
}

// parseMCPArgs parses flags for the MCP subcommand.
func parseMCPArgs(args []string) (mcpOptions, error) {
	var options mcpOptions
	fs := flag.NewFlagSet("mcp", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	defaultTransport := strings.TrimSpace(os.Getenv("MCP_TRANSPORT"))
	if defaultTransport == "" {
		defaultTransport = "streamablehttp"
	}
	fs.StringVar(&options.Transport, "transport", defaultTransport, "MCP transport (streamablehttp)")
	fs.StringVar(&options.ListenAddr, "listen", defaultMCPListenAddr, "Streamable HTTP listen address")
	fs.StringVar(&options.EndpointPath, "endpoint", "/mcp", "Streamable HTTP endpoint path")
	fs.StringVar(&options.DefaultGraph, "default-graph", "", "Default graph registry key override")
	fs.Var(newStringSliceValue(&options.GraphRefs), "graph", "Graph registry key to serve (repeatable)")
	fs.BoolVar(&options.DgraphStart.Enabled, "dgraph-start", false, "Start Dgraph Docker containers for graphs before serving")
	fs.StringVar(&options.DgraphStart.Name, "dgraph-name", "", "Dgraph Docker container name override (single graph)")
	fs.IntVar(&options.DgraphStart.GRPCPort, "dgraph-grpc-port", 0, "Dgraph gRPC host port override (single graph)")
	fs.IntVar(&options.DgraphStart.HTTPPort, "dgraph-http-port", 0, "Dgraph HTTP host port override (single graph)")
	fs.StringVar(&options.DgraphStart.Image, "dgraph-image", "", "Dgraph Docker image override")
	fs.StringVar(&options.DgraphStart.Volume, "dgraph-volume", "", "Dgraph Docker volume name override")
	if err := fs.Parse(args); err != nil {
		return mcpOptions{}, err
	}
	return options, nil
}

// mcpServer wires MCP tools to Hylla services.
type mcpServer struct {
	logger   ports.Logger      // logger reports MCP lifecycle events.
	storage  ports.StoragePort // storage is the default Dgraph storage port.
	config   core.Config       // config holds the resolved configuration.
	schema   string            // schema caches the Dgraph schema text.
	registry *graphRegistry    // registry resolves graph refs to backends.
	tasks    *taskManager      // tasks tracks in-flight ingest jobs.
	guard    guardrails        // guard enforces query guardrails.
	options  GlobalOptions     // options preserve CLI overrides for refresh.
}

// newMCPServer constructs an MCP server for Hylla.
func newMCPServer(logger ports.Logger, storage ports.StoragePort, config core.Config, schema string, options GlobalOptions) (*mcpServer, error) {
	registry, err := newGraphRegistry(logger, config, schema, storage)
	if err != nil {
		return nil, err
	}
	return &mcpServer{
		logger:   logger,
		storage:  storage,
		config:   config,
		schema:   schema,
		registry: registry,
		tasks:    newTaskManager(logger),
		guard:    newGuardrails(),
		options:  options,
	}, nil
}

// close releases graph-backed resources owned by the MCP server.
func (s *mcpServer) close() error {
	if s == nil || s.registry == nil {
		return nil
	}
	return s.registry.close()
}

// serve starts the MCP server using the requested transport.
func (s *mcpServer) serve(ctx context.Context, options mcpOptions) error {
	if s == nil {
		return fmt.Errorf("mcp server is nil")
	}
	httpServer, listenAddr, _, err := s.streamableHTTPServer(options)
	if err != nil {
		return err
	}
	if err := ensureTCPAddrAvailable(listenAddr); err != nil {
		return err
	}
	return httpServer.Start(listenAddr)
}

// streamableHTTPServer builds the MCP Streamable HTTP server and resolves defaults.
func (s *mcpServer) streamableHTTPServer(options mcpOptions) (*mcpserver.StreamableHTTPServer, string, string, error) {
	if s == nil {
		return nil, "", "", fmt.Errorf("mcp server is nil")
	}
	transport := strings.TrimSpace(strings.ToLower(options.Transport))
	if transport != "" && transport != "streamablehttp" {
		return nil, "", "", fmt.Errorf("unknown MCP transport %q", options.Transport)
	}
	endpoint := strings.TrimSpace(options.EndpointPath)
	if endpoint == "" {
		endpoint = "/mcp"
	}
	listenAddr := strings.TrimSpace(options.ListenAddr)
	if listenAddr == "" {
		listenAddr = defaultMCPListenAddr
	}
	serverOptions := []mcpserver.ServerOption{
		mcpserver.WithToolCapabilities(true),
		mcpserver.WithRecovery(),
	}
	if hooks := newMCPHooks(s.logger); hooks != nil {
		serverOptions = append(serverOptions, mcpserver.WithHooks(hooks))
	}
	mcpSrv := mcpserver.NewMCPServer("Hylla", "dev", serverOptions...)
	s.registerTools(mcpSrv)

	// Wire a custom HTTP server so we can log incoming MCP requests.
	customServer := &http.Server{}
	httpServer := mcpserver.NewStreamableHTTPServer(mcpSrv,
		mcpserver.WithEndpointPath(endpoint),
		// Prefer stateless Streamable HTTP session handling for local multi-client access.
		mcpserver.WithStateLess(true),
		mcpserver.WithStreamableHTTPServer(customServer),
	)
	customServer.Handler = s.mcpHTTPMux(endpoint, httpServer)
	return httpServer, listenAddr, endpoint, nil
}

// mcpHTTPMux returns an HTTP mux that logs MCP requests before routing them.
func (s *mcpServer) mcpHTTPMux(endpoint string, handler http.Handler) http.Handler {
	mux := http.NewServeMux()
	mux.Handle(endpoint, s.mcpHTTPLogger(handler))
	s.registerMCPDiscoveryHandlers(mux, endpoint)
	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		s.logMCPRequest(r, http.StatusNotFound, "", "")
		http.NotFound(w, r)
	})
	return mux
}

// registerMCPDiscoveryHandlers installs well-known MCP auth/discovery endpoints for client compatibility.
func (s *mcpServer) registerMCPDiscoveryHandlers(mux *http.ServeMux, endpoint string) {
	if mux == nil {
		return
	}
	s.registerMCPWellKnownHandler(mux, endpoint, "/.well-known/oauth-authorization-server", s.mcpOAuthDiscoveryHandler())
	s.registerMCPWellKnownHandler(mux, endpoint, "/.well-known/oauth-protected-resource", s.mcpProtectedResourceDiscoveryHandler(endpoint))
}

// registerMCPWellKnownHandler registers all compatibility path variants for one discovery endpoint.
func (s *mcpServer) registerMCPWellKnownHandler(mux *http.ServeMux, endpoint string, basePath string, handler http.Handler) {
	if mux == nil || handler == nil {
		return
	}
	endpoint = "/" + strings.Trim(strings.TrimSpace(endpoint), "/")
	if endpoint == "/" {
		endpoint = "/mcp"
	}
	basePath = "/" + strings.Trim(strings.TrimSpace(basePath), "/")
	if basePath == "/" {
		return
	}
	paths := map[string]struct{}{
		basePath: {},
		strings.TrimRight(basePath, "/") + endpoint: {},
		strings.TrimRight(endpoint, "/") + basePath: {},
	}
	for path := range paths {
		path = "/" + strings.Trim(strings.TrimSpace(path), "/")
		if path == "/" {
			continue
		}
		logged := s.mcpHTTPLogger(handler)
		mux.Handle(path, logged)
		mux.Handle(path+"/", logged)
	}
}

// mcpAuthMode returns the configured MCP auth mode.
func (s *mcpServer) mcpAuthMode() string {
	if s == nil {
		return "none"
	}
	mode := strings.ToLower(strings.TrimSpace(s.config.MCP.AuthMode))
	if mode == "" {
		return "none"
	}
	return mode
}

// mcpHTTPLogger logs inbound MCP requests with basic request metadata.
func (s *mcpServer) mcpHTTPLogger(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		rpcMethod, rpcID := "", ""
		var bodyCopy []byte
		if r.Method == http.MethodPost {
			rpcMethod, rpcID, bodyCopy = s.mcpRPCInfo(r)
		}
		if bodyCopy != nil {
			r.Body = io.NopCloser(bytes.NewReader(bodyCopy))
		}
		recorder := &mcpResponseRecorder{ResponseWriter: w}
		next.ServeHTTP(recorder, r)
		status := recorder.status
		if status == 0 {
			status = http.StatusOK
		}
		s.logMCPRequest(r, status, rpcMethod, rpcID)
	})
}

// mcpOAuthDiscoveryHandler serves OAuth authorization server metadata for MCP clients.
func (s *mcpServer) mcpOAuthDiscoveryHandler() http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		issuer := s.mcpOAuthIssuer(r)
		authMode := s.mcpAuthMode()
		payload := map[string]any{
			"issuer":                 issuer,
			"authorization_required": authMode == "oauth",
			"hylla_auth_mode":        authMode,
		}
		if authMode == "oauth" {
			payload["authorization_endpoint"] = issuer + "/oauth/authorize"
			payload["token_endpoint"] = issuer + "/oauth/token"
			payload["response_types_supported"] = []string{"code"}
			payload["grant_types_supported"] = []string{"authorization_code", "client_credentials"}
			payload["code_challenge_methods_supported"] = []string{"S256"}
			payload["token_endpoint_auth_methods_supported"] = []string{"client_secret_basic", "client_secret_post", "none"}
		} else {
			// Keep compatibility probing responses available while clearly signaling
			// that OSS/local mode does not require any OAuth login flow.
			payload["response_types_supported"] = []string{}
			payload["grant_types_supported"] = []string{}
			payload["code_challenge_methods_supported"] = []string{}
			payload["token_endpoint_auth_methods_supported"] = []string{}
		}
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusOK)
		if err := json.NewEncoder(w).Encode(payload); err != nil && s != nil && s.logger != nil {
			s.logger.Warn("mcp oauth discovery encode failed", "err", err)
		}
	}
}

// mcpProtectedResourceDiscoveryHandler serves OAuth protected resource metadata for MCP clients.
func (s *mcpServer) mcpProtectedResourceDiscoveryHandler(endpoint string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		issuer := s.mcpOAuthIssuer(r)
		endpoint = "/" + strings.Trim(strings.TrimSpace(endpoint), "/")
		if endpoint == "/" {
			endpoint = "/mcp"
		}
		resource := strings.TrimRight(issuer, "/") + endpoint
		authMode := s.mcpAuthMode()
		authorizationServers := []string{}
		if authMode == "oauth" {
			authorizationServers = append(authorizationServers, issuer)
		}
		bearerMethods := []string{}
		if authMode == "oauth" {
			bearerMethods = append(bearerMethods, "header")
		}
		payload := map[string]any{
			"resource":                 resource,
			"authorization_servers":    authorizationServers,
			"bearer_methods_supported": bearerMethods,
			"authorization_required":   authMode == "oauth",
			"hylla_auth_mode":          authMode,
		}
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusOK)
		if err := json.NewEncoder(w).Encode(payload); err != nil && s != nil && s.logger != nil {
			s.logger.Warn("mcp protected-resource discovery encode failed", "err", err)
		}
	}
}

// mcpOAuthIssuer derives the issuer URL for OAuth discovery responses.
func (s *mcpServer) mcpOAuthIssuer(r *http.Request) string {
	if r == nil {
		return "http://" + defaultMCPHostPort
	}
	scheme := "http"
	if r.TLS != nil {
		scheme = "https"
	}
	host := r.Host
	if host == "" {
		host = r.URL.Host
	}
	if host == "" {
		host = defaultMCPHostPort
	}
	return scheme + "://" + host
}

// newMCPHooks builds request lifecycle hooks for MCP diagnostics.
func newMCPHooks(logger ports.Logger) *mcpserver.Hooks {
	if logger == nil {
		return nil
	}
	hooks := &mcpserver.Hooks{}
	hooks.AddBeforeAny(func(_ context.Context, id any, method mcp.MCPMethod, _ any) {
		logger.Info("mcp request start", "method", string(method), "id", id)
	})
	hooks.AddOnSuccess(func(_ context.Context, id any, method mcp.MCPMethod, _ any, _ any) {
		logger.Info("mcp request success", "method", string(method), "id", id)
	})
	hooks.AddOnError(func(_ context.Context, id any, method mcp.MCPMethod, _ any, err error) {
		logger.Warn("mcp request error", "method", string(method), "id", id, "err", err)
	})
	return hooks
}

// mcpResponseRecorder captures HTTP response status for logging.
type mcpResponseRecorder struct {
	http.ResponseWriter
	status int
}

// WriteHeader records the response status code.
func (recorder *mcpResponseRecorder) WriteHeader(code int) {
	if recorder != nil {
		recorder.status = code
	}
	recorder.ResponseWriter.WriteHeader(code)
}

// Write ensures a status code is recorded before writing the body.
func (recorder *mcpResponseRecorder) Write(data []byte) (int, error) {
	if recorder != nil && recorder.status == 0 {
		recorder.status = http.StatusOK
	}
	return recorder.ResponseWriter.Write(data)
}

// mcpRPCInfo extracts JSON-RPC metadata from the request when possible.
func (s *mcpServer) mcpRPCInfo(r *http.Request) (string, string, []byte) {
	if r == nil || r.Method != http.MethodPost {
		return "", "", nil
	}
	if !strings.Contains(strings.ToLower(r.Header.Get("Content-Type")), "application/json") {
		return "", "", nil
	}
	body, err := io.ReadAll(r.Body)
	if err != nil || len(body) == 0 {
		return "", "", nil
	}
	trimmed := bytes.TrimSpace(body)
	if len(trimmed) == 0 {
		return "", "", body
	}
	if trimmed[0] == '[' {
		var batch []map[string]any
		if err := json.Unmarshal(trimmed, &batch); err != nil {
			return "", "", body
		}
		return mcpRPCInfoFromBatch(batch), "", body
	}
	var single map[string]any
	if err := json.Unmarshal(trimmed, &single); err != nil {
		return "", "", body
	}
	return mcpRPCInfoFromMap(single), "", body
}

// mcpRPCInfoFromBatch formats the method name for a batch request.
func mcpRPCInfoFromBatch(batch []map[string]any) string {
	if len(batch) == 0 {
		return ""
	}
	method := mcpRPCInfoFromMap(batch[0])
	if len(batch) > 1 && method != "" {
		return fmt.Sprintf("%s(+%d)", method, len(batch)-1)
	}
	return method
}

// mcpRPCInfoFromMap extracts the method name from a JSON-RPC envelope.
func mcpRPCInfoFromMap(message map[string]any) string {
	if message == nil {
		return ""
	}
	method, _ := message["method"].(string)
	return method
}

// logMCPRequest emits a structured log for MCP HTTP requests.
func (s *mcpServer) logMCPRequest(r *http.Request, status int, rpcMethod, rpcID string) {
	if s == nil || s.logger == nil || r == nil {
		return
	}
	fields := []any{
		"method", r.Method,
		"path", r.URL.Path,
		"remote", r.RemoteAddr,
		"session_id", r.Header.Get("Mcp-Session-Id"),
		"user_agent", r.UserAgent(),
	}
	if status != 0 {
		fields = append(fields, "status", status)
	}
	if rpcMethod != "" {
		fields = append(fields, "rpc_method", rpcMethod)
	}
	if rpcID != "" {
		fields = append(fields, "rpc_id", rpcID)
	}
	s.logger.Info("mcp http request", fields...)
}
