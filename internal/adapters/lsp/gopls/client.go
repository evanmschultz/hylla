// Package gopls implements the LSP port using the gopls language server.
package gopls

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	golang "github.com/evanmschultz/hylla/internal/lang/go"
	"golang.org/x/tools/go/packages"
)

// lspJSONRPCVersion identifies the JSON-RPC version used by LSP.
const lspJSONRPCVersion = "2.0"

// Client speaks LSP over stdio to gopls.
type Client struct {
	// cmd manages the gopls process lifecycle.
	cmd *exec.Cmd
	// stdin writes LSP requests to gopls.
	stdin io.WriteCloser
	// stdout reads LSP responses from gopls.
	stdout *bufio.Reader
	// rootURI anchors workspace-relative LSP requests.
	rootURI string
	// rootName names the workspace folder.
	rootName string
	// opened tracks which file URIs have been opened in gopls.
	opened map[string]bool
	// content caches the latest on-disk bytes sent to gopls per URI.
	content map[string][]byte
	// versions tracks LSP document versions for didChange.
	versions map[string]int
	// env stores the environment used for gopls and go list.
	env []string
	// logger emits debug-level diagnostics for gopls operations.
	logger Logger
	// debugLogging toggles extra gopls diagnostics like logfiles and rpc traces.
	debugLogging bool
	// stderrLog closes any gopls stderr logfile opened for diagnostics.
	stderrLog io.Closer
	// logFile stores the gopls logfile path when diagnostics are enabled.
	logFile string
	// stderrFile stores the gopls stderr logfile path when diagnostics are enabled.
	stderrFile string
	// cacheRoot stores the resolved cache root for diagnostics.
	cacheRoot string
	// mu guards the client caches and JSON-RPC state.
	mu sync.Mutex
	// nextID increments JSON-RPC request identifiers.
	nextID int64
}

// New starts gopls in stdio mode and performs initialization.
func New(ctx context.Context, rootDir string, optionFns ...Option) (*Client, error) {
	rootDir = strings.TrimSpace(rootDir)
	if rootDir == "" {
		return nil, fmt.Errorf("root dir is empty")
	}
	absRoot, err := filepath.Abs(rootDir)
	if err != nil {
		return nil, fmt.Errorf("abs root: %w", err)
	}

	opts := lspOptions{}
	for _, apply := range optionFns {
		if apply == nil {
			continue
		}
		apply(&opts)
	}
	cacheEnv, err := resolveCacheEnv(absRoot, opts.cacheDir, opts.envOverrides)
	if err != nil {
		return nil, err
	}

	goplsArgs := []string{"-mode=stdio"}
	var stderrLog io.Closer
	var logFile string
	var stderrFile string
	if opts.debugLogging {
		logDir := filepath.Join(cacheEnv.Root, "gopls-logs")
		if err := ensureWritableDir(logDir); err != nil {
			return nil, fmt.Errorf("gopls log dir: %w", err)
		}
		logFile, err = openLogFile(logDir, "gopls")
		if err != nil {
			return nil, fmt.Errorf("gopls logfile: %w", err)
		}
		stderrFile, stderrLog, err = openLogFileWithHandle(logDir, "gopls-stderr")
		if err != nil {
			return nil, fmt.Errorf("gopls stderr logfile: %w", err)
		}
		goplsArgs = append(goplsArgs, "-logfile="+logFile, "-rpc.trace")
	}

	// The startup context should bound initialization work, not the full gopls
	// process lifetime during longer structural ingest runs.
	cmd := exec.Command("gopls", goplsArgs...)
	cmd.Env = cacheEnv.Env
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return nil, fmt.Errorf("gopls stdin: %w", err)
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return nil, fmt.Errorf("gopls stdout: %w", err)
	}
	if stderrLog != nil {
		if stderrWriter, ok := stderrLog.(io.Writer); ok {
			cmd.Stderr = stderrWriter
		} else {
			cmd.Stderr = os.Stderr
		}
	} else {
		cmd.Stderr = os.Stderr
	}

	if opts.logger != nil {
		opts.logger.Debug(
			"gopls start",
			"root", absRoot,
			"cache_root", cacheEnv.Root,
			"gocache", cacheEnv.BuildDir,
			"gomodcache", cacheEnv.ModDir,
			"xdg_cache_home", cacheEnv.XDGDir,
			"logfile", logFile,
			"stderr_log", stderrFile,
			"debug_logging", opts.debugLogging,
		)
	}
	if err := cmd.Start(); err != nil {
		return nil, fmt.Errorf("start gopls: %w", err)
	}

	client := &Client{
		cmd:          cmd,
		stdin:        stdin,
		stdout:       bufio.NewReader(stdout),
		rootURI:      fileURI(absRoot),
		rootName:     filepath.Base(absRoot),
		opened:       make(map[string]bool),
		content:      make(map[string][]byte),
		versions:     make(map[string]int),
		env:          cacheEnv.Env,
		logger:       opts.logger,
		debugLogging: opts.debugLogging,
		stderrLog:    stderrLog,
		logFile:      logFile,
		stderrFile:   stderrFile,
		cacheRoot:    cacheEnv.Root,
	}
	client.debug("gopls started", "pid", cmd.Process.Pid, "logfile", logFile, "stderr_log", stderrFile)
	if err := client.initialize(ctx); err != nil {
		_ = client.Close()
		return nil, err
	}
	return client, nil
}

// Close shuts down the gopls process.
func (c *Client) Close() error {
	if c == nil {
		return nil
	}
	c.debug("gopls shutdown requested", "logfile", c.logFile, "stderr_log", c.stderrFile)
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()

	shutdownDone := make(chan struct{})
	go func() {
		_ = c.call(ctx, "shutdown", nil, nil)
		_ = c.notify(ctx, "exit", nil)
		close(shutdownDone)
	}()

	select {
	case <-shutdownDone:
	case <-ctx.Done():
	}

	if c.cmd == nil {
		return nil
	}

	waitDone := make(chan error, 1)
	go func() {
		waitDone <- c.cmd.Wait()
	}()

	select {
	case err := <-waitDone:
		c.debug("gopls exited", "err", err)
		if c.stderrLog != nil {
			_ = c.stderrLog.Close()
		}
		return err
	case <-ctx.Done():
		if c.cmd.Process != nil {
			_ = c.cmd.Process.Kill()
		}
		err := <-waitDone
		c.debug("gopls exited after kill", "err", err)
		if c.stderrLog != nil {
			_ = c.stderrLog.Close()
		}
		return err
	}
}

// Definition resolves the canonical definition of the symbol at the given position.
func (c *Client) Definition(ctx context.Context, fileURI string, pos golang.Position) (def golang.Definition, err error) {
	start := time.Now()
	defer func() {
		c.requestDebug("gopls definition failed", err, "uri", fileURI, "pos", pos, "duration", time.Since(start))
	}()
	if err := c.didOpen(ctx, fileURI); err != nil {
		return golang.Definition{}, err
	}
	content, err := c.contentForURI(fileURI)
	if err != nil {
		return golang.Definition{}, err
	}
	lspPos := golang.PositionToUTF16(pos, content)
	params := map[string]any{
		"textDocument": map[string]any{"uri": fileURI},
		"position":     map[string]any{"line": lspPos.Line, "character": lspPos.Column},
	}
	var raw json.RawMessage
	if err := c.call(ctx, "textDocument/definition", params, &raw); err != nil {
		return golang.Definition{}, err
	}
	loc, err := parseLocation(raw)
	if err != nil {
		return golang.Definition{}, err
	}
	if loc.URI != "" {
		targetContent, err := c.contentForURI(loc.URI)
		if err != nil {
			if !errors.Is(err, os.ErrNotExist) {
				return golang.Definition{}, err
			}
		} else {
			loc.Range.Start = golang.PositionFromUTF16(loc.Range.Start, targetContent)
			loc.Range.End = golang.PositionFromUTF16(loc.Range.End, targetContent)
		}
	}
	return golang.Definition{
		URI:      loc.URI,
		Position: loc.Range.Start,
	}, nil
}

// PackageInfo returns package metadata for the file; TODO: enrich with gopls.
func (c *Client) PackageInfo(ctx context.Context, fileURI string) (info golang.PackageInfo, err error) {
	start := time.Now()
	defer func() {
		c.requestDebug("gopls package info failed", err, "uri", fileURI, "duration", time.Since(start))
	}()
	path, err := uriToPath(fileURI)
	if err != nil {
		return golang.PackageInfo{}, err
	}
	info, err = packageInfoFromPath(ctx, path, c.env)
	if err != nil {
		return golang.PackageInfo{}, err
	}
	return info, nil
}

// References returns reference locations for the symbol at the given position.
func (c *Client) References(ctx context.Context, fileURI string, pos golang.Position) (refs []golang.Reference, err error) {
	start := time.Now()
	defer func() {
		c.requestDebug("gopls references failed", err, "uri", fileURI, "pos", pos, "duration", time.Since(start))
	}()
	if err := c.didOpen(ctx, fileURI); err != nil {
		return nil, err
	}
	content, err := c.contentForURI(fileURI)
	if err != nil {
		return nil, err
	}
	lspPos := golang.PositionToUTF16(pos, content)
	params := map[string]any{
		"textDocument": map[string]any{"uri": fileURI},
		"position":     map[string]any{"line": lspPos.Line, "character": lspPos.Column},
		"context":      map[string]any{"includeDeclaration": true},
	}
	var raw json.RawMessage
	if err := c.call(ctx, "textDocument/references", params, &raw); err != nil {
		return nil, err
	}
	locations, err := parseLocations(raw)
	if err != nil {
		return nil, err
	}
	refs = make([]golang.Reference, 0, len(locations))
	for _, loc := range locations {
		if loc.URI != "" {
			targetContent, err := c.contentForURI(loc.URI)
			if err != nil {
				return nil, err
			}
			loc.Range.Start = golang.PositionFromUTF16(loc.Range.Start, targetContent)
			loc.Range.End = golang.PositionFromUTF16(loc.Range.End, targetContent)
		}
		refs = append(refs, golang.Reference{
			URI:   loc.URI,
			Range: loc.Range,
		})
	}
	return refs, nil
}

// Doc returns hover documentation for the symbol at the given position.
func (c *Client) Doc(ctx context.Context, fileURI string, pos golang.Position) (doc string, err error) {
	start := time.Now()
	defer func() {
		c.requestDebug("gopls doc failed", err, "uri", fileURI, "pos", pos, "duration", time.Since(start))
	}()
	if err := c.didOpen(ctx, fileURI); err != nil {
		return "", err
	}
	content, err := c.contentForURI(fileURI)
	if err != nil {
		return "", err
	}
	lspPos := golang.PositionToUTF16(pos, content)
	params := map[string]any{
		"textDocument": map[string]any{"uri": fileURI},
		"position":     map[string]any{"line": lspPos.Line, "character": lspPos.Column},
	}
	var raw json.RawMessage
	if err := c.call(ctx, "textDocument/hover", params, &raw); err != nil {
		return "", err
	}
	doc, err = parseHoverContents(raw)
	if err != nil {
		return "", err
	}
	return doc, nil
}

// initialize sends the LSP initialize request and the initialized notification.
func (c *Client) initialize(ctx context.Context) error {
	params := map[string]any{
		"processId": os.Getpid(),
		"rootUri":   c.rootURI,
		"capabilities": map[string]any{
			"workspace": map[string]any{
				"workspaceFolders": true,
			},
		},
		"workspaceFolders": []map[string]any{
			{"uri": c.rootURI, "name": c.rootName},
		},
	}
	var result json.RawMessage
	if err := c.call(ctx, "initialize", params, &result); err != nil {
		return fmt.Errorf("gopls initialize: %w", err)
	}
	if err := c.notify(ctx, "initialized", map[string]any{}); err != nil {
		return fmt.Errorf("gopls initialized: %w", err)
	}
	return nil
}

// didOpen ensures a document is opened with gopls and refreshed before queries.
func (c *Client) didOpen(ctx context.Context, fileURI string) error {
	path, err := uriToPath(fileURI)
	if err != nil {
		return err
	}
	content, err := os.ReadFile(path)
	if err != nil {
		return fmt.Errorf("read source: %w", err)
	}

	c.mu.Lock()
	opened := c.opened[fileURI]
	cached := c.content[fileURI]
	version := c.versions[fileURI]
	if !opened {
		version = 1
		c.opened[fileURI] = true
		c.content[fileURI] = content
		c.versions[fileURI] = version
		c.mu.Unlock()
		params := map[string]any{
			"textDocument": map[string]any{
				"uri":        fileURI,
				"languageId": "go",
				"version":    version,
				"text":       string(content),
			},
		}
		return c.notify(ctx, "textDocument/didOpen", params)
	}
	if bytes.Equal(cached, content) {
		c.mu.Unlock()
		return nil
	}
	version++
	c.content[fileURI] = content
	c.versions[fileURI] = version
	c.mu.Unlock()

	params := map[string]any{
		"textDocument": map[string]any{
			"uri":     fileURI,
			"version": version,
		},
		"contentChanges": []map[string]any{
			{"text": string(content)},
		},
	}
	return c.notify(ctx, "textDocument/didChange", params)
}

// contentForURI returns cached file contents or reads them from disk.
func (c *Client) contentForURI(fileURI string) ([]byte, error) {
	if c == nil {
		return nil, fmt.Errorf("client is nil")
	}
	c.mu.Lock()
	if content, ok := c.content[fileURI]; ok {
		c.mu.Unlock()
		return content, nil
	}
	c.mu.Unlock()

	path, err := uriToPath(fileURI)
	if err != nil {
		return nil, err
	}
	content, err := os.ReadFile(path)
	if err != nil {
		return nil, fmt.Errorf("read source: %w", err)
	}
	c.mu.Lock()
	c.content[fileURI] = content
	c.mu.Unlock()
	return content, nil
}

// call sends a JSON-RPC request and waits for the matching response.
func (c *Client) call(ctx context.Context, method string, params any, result any) (err error) {
	c.mu.Lock()
	defer c.mu.Unlock()

	id := atomic.AddInt64(&c.nextID, 1)
	req := map[string]any{
		"jsonrpc": lspJSONRPCVersion,
		"id":      id,
		"method":  method,
		"params":  params,
	}
	payload, err := json.Marshal(req)
	if err != nil {
		return fmt.Errorf("marshal request: %w", err)
	}
	if err := writeMessage(c.stdin, payload); err != nil {
		err = fmt.Errorf("gopls %s write: %w", method, err)
		c.debug("gopls request write failed", "method", method, "err", err)
		return err
	}

	for {
		msg, err := readMessage(ctx, c.stdout)
		if err != nil {
			err = fmt.Errorf("gopls %s read: %w", method, err)
			c.debug("gopls request read failed", "method", method, "err", err)
			return err
		}
		if msg.Method != "" && msg.ID != nil {
			if err := c.handleServerRequest(ctx, msg); err != nil {
				return err
			}
			continue
		}
		if msg.ID == nil {
			continue
		}
		if *msg.ID != id {
			continue
		}
		if msg.Error != nil {
			err := fmt.Errorf("gopls %s: %s", method, msg.Error.Message)
			if !shouldSuppressRequestDebug("gopls request returned error", method, err) {
				c.debug("gopls request returned error", "method", method, "err", err)
			}
			return err
		}
		if result != nil {
			if err := json.Unmarshal(msg.Result, result); err != nil {
				err = fmt.Errorf("decode response: %w", err)
				c.debug("gopls request decode failed", "method", method, "err", err)
				return err
			}
		}
		return nil
	}
}

// notify sends a JSON-RPC notification with no response.
func (c *Client) notify(ctx context.Context, method string, params any) error {
	c.mu.Lock()
	defer c.mu.Unlock()

	req := map[string]any{
		"jsonrpc": lspJSONRPCVersion,
		"method":  method,
		"params":  params,
	}
	payload, err := json.Marshal(req)
	if err != nil {
		return fmt.Errorf("marshal notification: %w", err)
	}
	if err := writeMessage(c.stdin, payload); err != nil {
		err = fmt.Errorf("gopls %s write: %w", method, err)
		c.debug("gopls notification write failed", "method", method, "err", err)
		return err
	}
	return nil
}

// handleServerRequest responds to gopls-initiated requests to avoid deadlocks.
func (c *Client) handleServerRequest(ctx context.Context, msg rpcMessage) error {
	_ = ctx
	if c == nil {
		return fmt.Errorf("client is nil")
	}
	if msg.ID == nil {
		return nil
	}
	switch msg.Method {
	case "workspace/configuration":
		var params struct {
			Items []struct{} `json:"items"`
		}
		_ = json.Unmarshal(msg.Params, &params)
		result := make([]map[string]any, len(params.Items))
		for i := range result {
			result[i] = map[string]any{}
		}
		return c.respond(*msg.ID, result, nil)
	case "window/workDoneProgress/create", "client/registerCapability", "client/unregisterCapability":
		return c.respond(*msg.ID, nil, nil)
	default:
		return c.respond(*msg.ID, nil, nil)
	}
}

// respond sends a JSON-RPC response payload to gopls.
func (c *Client) respond(id int64, result any, errResp *rpcError) error {
	payload := map[string]any{
		"jsonrpc": lspJSONRPCVersion,
		"id":      id,
	}
	if errResp != nil {
		payload["error"] = errResp
	} else {
		payload["result"] = result
	}
	raw, err := json.Marshal(payload)
	if err != nil {
		return fmt.Errorf("marshal response: %w", err)
	}
	return writeMessage(c.stdin, raw)
}

// debug emits a debug-level diagnostic when a logger is configured.
func (c *Client) debug(msg string, keyvals ...any) {
	if c == nil || c.logger == nil || !c.debugLogging {
		return
	}
	c.logger.Debug(msg, keyvals...)
}

// requestDebug emits per-request diagnostics only for error paths.
func (c *Client) requestDebug(msg string, err error, keyvals ...any) {
	if c == nil || c.logger == nil || err == nil {
		return
	}
	if shouldSuppressRequestDebug(msg, "", err) {
		return
	}
	c.debug(msg, append(keyvals, "err", err)...)
}

// shouldSuppressRequestDebug reports whether a known inactive-file error should stay out of per-request debug logs.
func shouldSuppressRequestDebug(msg string, method string, err error) bool {
	if err == nil || !isInactiveFileError(err) {
		return false
	}
	switch method {
	case "textDocument/definition", "textDocument/references", "textDocument/hover":
		return true
	}
	switch msg {
	case "gopls definition failed", "gopls package info failed", "gopls references failed", "gopls doc failed":
		return true
	}
	return false
}

// isInactiveFileError reports whether the error came from a file excluded from the active build/package graph.
func isInactiveFileError(err error) bool {
	if err == nil {
		return false
	}
	msg := strings.ToLower(err.Error())
	return strings.Contains(msg, "no package metadata for file") ||
		strings.Contains(msg, "build constraints exclude") ||
		strings.Contains(msg, "excluded by build tags")
}

// openLogFile returns a logfile path within the directory.
func openLogFile(dir, prefix string) (string, error) {
	if strings.TrimSpace(dir) == "" {
		return "", fmt.Errorf("log dir is empty")
	}
	if strings.TrimSpace(prefix) == "" {
		return "", fmt.Errorf("log prefix is empty")
	}
	name := fmt.Sprintf("%s-%d.log", prefix, time.Now().UTC().UnixNano())
	return filepath.Join(dir, name), nil
}

// openLogFileWithHandle creates a logfile and returns its path and handle.
func openLogFileWithHandle(dir, prefix string) (string, io.Closer, error) {
	path, err := openLogFile(dir, prefix)
	if err != nil {
		return "", nil, err
	}
	handle, err := os.Create(path)
	if err != nil {
		return "", nil, err
	}
	return path, handle, nil
}

// rpcMessage captures a JSON-RPC response envelope.
type rpcMessage struct {
	ID     *int64          `json:"id,omitempty"`
	Method string          `json:"method,omitempty"`
	Params json.RawMessage `json:"params,omitempty"`
	Result json.RawMessage `json:"result,omitempty"`
	Error  *rpcError       `json:"error,omitempty"`
}

// rpcError captures a JSON-RPC error response.
type rpcError struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

// readMessage reads a single JSON-RPC message from the stream.
func readMessage(ctx context.Context, r *bufio.Reader) (rpcMessage, error) {
	var msg rpcMessage
	length := 0

	for {
		select {
		case <-ctx.Done():
			return msg, ctx.Err()
		default:
		}
		line, err := r.ReadString('\n')
		if err != nil {
			return msg, fmt.Errorf("read header: %w", err)
		}
		line = strings.TrimSpace(line)
		if line == "" {
			break
		}
		parts := strings.SplitN(line, ":", 2)
		if len(parts) != 2 {
			continue
		}
		if strings.EqualFold(parts[0], "Content-Length") {
			value := strings.TrimSpace(parts[1])
			parsed, err := strconv.Atoi(value)
			if err != nil {
				return msg, fmt.Errorf("parse content length: %w", err)
			}
			length = parsed
		}
	}
	if length <= 0 {
		return msg, fmt.Errorf("missing content length")
	}
	payload := make([]byte, length)
	if _, err := io.ReadFull(r, payload); err != nil {
		return msg, fmt.Errorf("read body: %w", err)
	}
	if err := json.Unmarshal(payload, &msg); err != nil {
		return msg, fmt.Errorf("decode message: %w", err)
	}
	return msg, nil
}

// writeMessage writes a JSON-RPC message with Content-Length framing.
func writeMessage(w io.Writer, payload []byte) error {
	_, err := fmt.Fprintf(w, "Content-Length: %d\r\n\r\n%s", len(payload), payload)
	if err != nil {
		return fmt.Errorf("write message: %w", err)
	}
	return nil
}

// location models LSP Location or LocationLink payloads.
type location struct {
	URI         string       `json:"uri"`
	Range       golang.Range `json:"range"`
	TargetURI   string       `json:"targetUri"`
	TargetRange golang.Range `json:"targetRange"`
}

// parseLocation decodes a definition response into a single location.
func parseLocation(raw json.RawMessage) (location, error) {
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 || bytes.Equal(trimmed, []byte("null")) {
		return location{}, nil
	}

	var loc location
	if err := json.Unmarshal(trimmed, &loc); err == nil && loc.URI != "" {
		return loc, nil
	}

	var list []location
	if err := json.Unmarshal(trimmed, &list); err == nil && len(list) > 0 {
		if list[0].URI != "" {
			return list[0], nil
		}
		if list[0].TargetURI != "" {
			return location{
				URI:   list[0].TargetURI,
				Range: list[0].TargetRange,
			}, nil
		}
	}

	var links []location
	if err := json.Unmarshal(trimmed, &links); err == nil && len(links) > 0 {
		link := links[0]
		return location{
			URI:   link.TargetURI,
			Range: link.TargetRange,
		}, nil
	}
	return location{}, fmt.Errorf("unsupported location response")
}

// parseLocations decodes a references response into a list of locations.
func parseLocations(raw json.RawMessage) ([]location, error) {
	if len(raw) == 0 {
		return nil, nil
	}
	var list []location
	if err := json.Unmarshal(raw, &list); err == nil {
		return list, nil
	}
	var single location
	if err := json.Unmarshal(raw, &single); err == nil && single.URI != "" {
		return []location{single}, nil
	}
	return nil, fmt.Errorf("unsupported locations response")
}

// parseHoverContents extracts plain text from an LSP hover response.
func parseHoverContents(raw json.RawMessage) (string, error) {
	if len(raw) == 0 {
		return "", nil
	}
	var envelope struct {
		Contents any `json:"contents"`
	}
	if err := json.Unmarshal(raw, &envelope); err != nil {
		return "", fmt.Errorf("parse hover response: %w", err)
	}
	text := hoverContentsToString(envelope.Contents)
	return strings.TrimSpace(text), nil
}

// hoverContentsToString normalizes hover payloads into a single string.
func hoverContentsToString(contents any) string {
	switch val := contents.(type) {
	case nil:
		return ""
	case string:
		return val
	case map[string]any:
		if value, ok := val["value"].(string); ok {
			return value
		}
	case []any:
		parts := make([]string, 0, len(val))
		for _, item := range val {
			parts = append(parts, hoverContentsToString(item))
		}
		return strings.Join(parts, "\n\n")
	}
	return ""
}

// fileURI converts a filesystem path to a file:// URI.
func fileURI(path string) string {
	uri := url.URL{Scheme: "file", Path: filepath.ToSlash(path)}
	return uri.String()
}

// uriToPath converts a file:// URI to a filesystem path.
func uriToPath(uri string) (string, error) {
	parsed, err := url.Parse(uri)
	if err != nil {
		return "", fmt.Errorf("parse uri: %w", err)
	}
	return filepath.FromSlash(parsed.Path), nil
}

// packageInfoFromPath resolves package metadata for the directory containing a file.
func packageInfoFromPath(ctx context.Context, filePath string, env []string) (golang.PackageInfo, error) {
	if strings.TrimSpace(filePath) == "" {
		return golang.PackageInfo{}, fmt.Errorf("file path is empty")
	}
	cfg := &packages.Config{
		Context: ctx,
		Dir:     filepath.Dir(filePath),
		Mode:    packages.NeedName | packages.NeedModule | packages.NeedFiles | packages.NeedCompiledGoFiles,
	}
	if len(env) > 0 {
		cfg.Env = env
	}
	pkgs, err := packages.Load(cfg, "file="+filePath)
	if err != nil {
		return golang.PackageInfo{}, fmt.Errorf("load package: %w", err)
	}
	if len(pkgs) == 0 {
		return packageInfoFromModuleRoot(filePath)
	}
	pkg := pkgs[0]
	if err := packageLoadError(pkg); err != nil {
		if isBuildConstraintError(err) {
			return packageInfoFromModuleRoot(filePath)
		}
		return golang.PackageInfo{}, err
	}
	info := golang.PackageInfo{
		ImportPath: pkg.PkgPath,
		Name:       pkg.Name,
	}
	if pkg.Module != nil {
		info.ModulePath = pkg.Module.Path
		info.ModuleVersion = pkg.Module.Version
		info.GoVersion = pkg.Module.GoVersion
	}
	return info, nil
}

// packageLoadError joins package load errors into a single failure.
func packageLoadError(pkg *packages.Package) error {
	if pkg == nil {
		return fmt.Errorf("package is nil")
	}
	if len(pkg.Errors) == 0 {
		return nil
	}
	var parts []string
	for _, err := range pkg.Errors {
		parts = append(parts, err.Error())
	}
	if len(parts) == 0 {
		return nil
	}
	return fmt.Errorf("package load errors: %s", strings.Join(parts, "; "))
}

// isBuildConstraintError reports whether a package load error is build-tag related.
func isBuildConstraintError(err error) bool {
	if err == nil {
		return false
	}
	msg := strings.ToLower(err.Error())
	return strings.Contains(msg, "build constraints exclude all go files") ||
		strings.Contains(msg, "no go files in") ||
		strings.Contains(msg, "no go files")
}

// packageInfoFromModuleRoot derives package info from go.mod when build tags exclude files.
func packageInfoFromModuleRoot(filePath string) (golang.PackageInfo, error) {
	root, err := moduleRootFromPath(filePath)
	if err != nil {
		return golang.PackageInfo{}, err
	}
	modulePath, goVersion, err := moduleInfoFromGoMod(filepath.Join(root, "go.mod"))
	if err != nil {
		return golang.PackageInfo{}, err
	}
	rel, err := filepath.Rel(root, filepath.Dir(filePath))
	if err != nil {
		return golang.PackageInfo{}, fmt.Errorf("relative import path: %w", err)
	}
	importPath := modulePath
	if rel != "." {
		importPath = modulePath + "/" + filepath.ToSlash(rel)
	}
	name, _ := packageNameFromFile(filePath)
	return golang.PackageInfo{
		ImportPath: importPath,
		Name:       name,
		ModulePath: modulePath,
		GoVersion:  goVersion,
	}, nil
}

// moduleRootFromPath walks upward to find a go.mod file.
func moduleRootFromPath(filePath string) (string, error) {
	if strings.TrimSpace(filePath) == "" {
		return "", fmt.Errorf("file path is empty")
	}
	dir := filepath.Dir(filePath)
	for {
		if _, err := os.Stat(filepath.Join(dir, "go.mod")); err == nil {
			return dir, nil
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return "", fmt.Errorf("go.mod not found for %s", filePath)
		}
		dir = parent
	}
}

// moduleInfoFromGoMod extracts module path and Go version from a go.mod file.
func moduleInfoFromGoMod(path string) (string, string, error) {
	file, err := os.Open(path)
	if err != nil {
		return "", "", fmt.Errorf("open go.mod: %w", err)
	}
	defer func() {
		_ = file.Close()
	}()

	var modulePath string
	var goVersion string
	scanner := bufio.NewScanner(file)
	for scanner.Scan() {
		line := strings.TrimSpace(scanner.Text())
		if line == "" || strings.HasPrefix(line, "//") {
			continue
		}
		fields := strings.Fields(line)
		if len(fields) < 2 {
			continue
		}
		switch fields[0] {
		case "module":
			modulePath = fields[1]
		case "go":
			goVersion = fields[1]
		}
		if modulePath != "" && goVersion != "" {
			break
		}
	}
	if err := scanner.Err(); err != nil {
		return "", "", fmt.Errorf("scan go.mod: %w", err)
	}
	if modulePath == "" {
		return "", "", fmt.Errorf("module path missing in go.mod")
	}
	return modulePath, goVersion, nil
}

// packageNameFromFile extracts the package name from a Go source file.
func packageNameFromFile(path string) (string, error) {
	content, err := os.ReadFile(path)
	if err != nil {
		return "", fmt.Errorf("read source: %w", err)
	}
	scanner := bufio.NewScanner(strings.NewReader(string(content)))
	for scanner.Scan() {
		line := strings.TrimSpace(scanner.Text())
		if strings.HasPrefix(line, "package ") {
			fields := strings.Fields(line)
			if len(fields) >= 2 {
				return fields[1], nil
			}
			break
		}
	}
	if err := scanner.Err(); err != nil {
		return "", fmt.Errorf("scan package name: %w", err)
	}
	return "", fmt.Errorf("package name not found in %s", path)
}
