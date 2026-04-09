package gopls

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"golang.org/x/tools/go/packages"
)

// recordingLogger captures debug messages for unit assertions.
type recordingLogger struct {
	messages []string
	keyvals  [][]any
}

// Debug records one debug log message.
func (l *recordingLogger) Debug(msg string, keyvals ...any) {
	if l == nil {
		return
	}
	l.messages = append(l.messages, msg)
	l.keyvals = append(l.keyvals, append([]any(nil), keyvals...))
}

// TestClient_RequestDebug_SuccessSuppressed verifies successful request traces stay out of the debug stream.
func TestClient_RequestDebug_SuccessSuppressed(t *testing.T) {
	t.Parallel()

	logger := &recordingLogger{}
	client := &Client{
		logger:       logger,
		debugLogging: true,
	}

	client.requestDebug("gopls definition failed", nil, "uri", "file:///tmp/main.go")

	if len(logger.messages) != 0 {
		t.Fatalf("expected no request debug logs for successful requests, got %#v", logger.messages)
	}
}

// TestClient_RequestDebug_DisabledSuppressed verifies request traces stay quiet when deep gopls logging is disabled.
func TestClient_RequestDebug_DisabledSuppressed(t *testing.T) {
	t.Parallel()

	logger := &recordingLogger{}
	client := &Client{
		logger:       logger,
		debugLogging: false,
	}

	client.requestDebug("gopls definition failed", errors.New("boom"), "uri", "file:///tmp/main.go", "duration", "12ms")

	if len(logger.messages) != 0 {
		t.Fatalf("expected no request debug logs when deep logging is disabled, got %#v", logger.messages)
	}
}

// TestClient_RequestDebug_FailureLogged verifies failed requests still surface a concise debug diagnostic when deep logging is enabled.
func TestClient_RequestDebug_FailureLogged(t *testing.T) {
	t.Parallel()

	logger := &recordingLogger{}
	client := &Client{
		logger:       logger,
		debugLogging: true,
	}

	client.requestDebug("gopls definition failed", errors.New("boom"), "uri", "file:///tmp/main.go", "duration", "12ms")

	if len(logger.messages) != 1 {
		t.Fatalf("expected one request debug log, got %d", len(logger.messages))
	}
	if logger.messages[0] != "gopls definition failed" {
		t.Fatalf("request debug message = %q, want %q", logger.messages[0], "gopls definition failed")
	}
	if len(logger.keyvals[0]) != 6 {
		t.Fatalf("request debug keyvals length = %d, want 6", len(logger.keyvals[0]))
	}
	if key, ok := logger.keyvals[0][4].(string); !ok || key != "err" {
		t.Fatalf("expected final key to be err, got %#v", logger.keyvals[0])
	}
}

// TestClient_RequestDebug_InactiveFileDefinitionSuppressed verifies inactive-file definition misses stay out of debug logs.
func TestClient_RequestDebug_InactiveFileDefinitionSuppressed(t *testing.T) {
	t.Parallel()

	logger := &recordingLogger{}
	client := &Client{
		logger:       logger,
		debugLogging: true,
	}

	client.requestDebug(
		"gopls definition failed",
		errors.New("gopls textDocument/definition: no package metadata for file file:///tmp/repo/live_test.go"),
		"uri", "file:///tmp/repo/live_test.go",
	)

	if len(logger.messages) != 0 {
		t.Fatalf("expected inactive-file definition noise to stay suppressed, got %#v", logger.messages)
	}
}

// TestShouldSuppressRequestDebug_MethodSpecificSuppression verifies generic call-site request errors are also suppressed for inactive files.
func TestShouldSuppressRequestDebug_MethodSpecificSuppression(t *testing.T) {
	t.Parallel()

	err := errors.New("gopls textDocument/definition: no package metadata for file file:///tmp/repo/live_test.go")
	if !shouldSuppressRequestDebug("gopls request returned error", "textDocument/definition", err) {
		t.Fatal("expected inactive definition request to be suppressed")
	}
	if shouldSuppressRequestDebug("gopls request returned error", "workspace/symbol", err) {
		t.Fatal("did not expect unrelated methods to be suppressed")
	}
}

// TestParseLocation_NullResult verifies definition lookups tolerate legal null results.
func TestParseLocation_NullResult(t *testing.T) {
	t.Parallel()

	loc, err := parseLocation(json.RawMessage("null"))
	if err != nil {
		t.Fatalf("parseLocation(null) error = %v", err)
	}
	if loc.URI != "" {
		t.Fatalf("parseLocation(null) URI = %q, want empty", loc.URI)
	}
}

// TestClient_ContentForURI_CachesDiskReads verifies the helper reads from disk once and then serves cached bytes.
func TestClient_ContentForURI_CachesDiskReads(t *testing.T) {
	t.Parallel()

	dir := t.TempDir()
	targetPath := filepath.Join(dir, "main.go")
	if err := os.WriteFile(targetPath, []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	client := &Client{content: make(map[string][]byte)}

	uri := fileURI(targetPath)
	content, err := client.contentForURI(uri)
	if err != nil {
		t.Fatalf("contentForURI(first): %v", err)
	}
	if got := string(content); got != "package main\n" {
		t.Fatalf("contentForURI(first) = %q, want package source", got)
	}
	if err := os.WriteFile(targetPath, []byte("package stale\n"), 0o600); err != nil {
		t.Fatalf("rewrite main.go: %v", err)
	}
	content, err = client.contentForURI(uri)
	if err != nil {
		t.Fatalf("contentForURI(cached): %v", err)
	}
	if got := string(content); got != "package main\n" {
		t.Fatalf("contentForURI(cached) = %q, want cached original", got)
	}
}

// TestParseLocations_Variants verifies references payloads accept list and single-location envelopes.
func TestParseLocations_Variants(t *testing.T) {
	t.Parallel()

	list, err := parseLocations(json.RawMessage(`[{"uri":"file:///tmp/a.go","range":{"start":{"line":1,"character":2},"end":{"line":1,"character":3}}}]`))
	if err != nil {
		t.Fatalf("parseLocations(list): %v", err)
	}
	if len(list) != 1 || list[0].URI != "file:///tmp/a.go" {
		t.Fatalf("parseLocations(list) = %#v, want one location", list)
	}

	single, err := parseLocations(json.RawMessage(`{"uri":"file:///tmp/b.go","range":{"start":{"line":2,"character":4},"end":{"line":2,"character":7}}}`))
	if err != nil {
		t.Fatalf("parseLocations(single): %v", err)
	}
	if len(single) != 1 || single[0].URI != "file:///tmp/b.go" {
		t.Fatalf("parseLocations(single) = %#v, want one location", single)
	}
}

// TestParseHoverContents_Variants verifies hover parsing normalizes strings, markup envelopes, and arrays.
func TestParseHoverContents_Variants(t *testing.T) {
	t.Parallel()

	doc, err := parseHoverContents(json.RawMessage(`{"contents":{"value":"hello"}}`))
	if err != nil {
		t.Fatalf("parseHoverContents(markup): %v", err)
	}
	if doc != "hello" {
		t.Fatalf("parseHoverContents(markup) = %q, want hello", doc)
	}

	doc, err = parseHoverContents(json.RawMessage(`{"contents":["first",{"value":"second"}]}`))
	if err != nil {
		t.Fatalf("parseHoverContents(array): %v", err)
	}
	if doc != "first\n\nsecond" {
		t.Fatalf("parseHoverContents(array) = %q, want joined contents", doc)
	}
}

// TestFileURI_RoundTrip verifies file URIs convert to paths and back without losing separators.
func TestFileURI_RoundTrip(t *testing.T) {
	t.Parallel()

	path := filepath.Join(string(filepath.Separator), "tmp", "repo", "main.go")
	uri := fileURI(path)
	if !strings.HasPrefix(uri, "file:///") {
		t.Fatalf("fileURI() = %q, want file URI", uri)
	}
	roundTrip, err := uriToPath(uri)
	if err != nil {
		t.Fatalf("uriToPath(): %v", err)
	}
	if roundTrip != path {
		t.Fatalf("uri round trip = %q, want %q", roundTrip, path)
	}
}

// TestOpenLogFile_Validation verifies log-file helpers reject empty inputs and create one writable handle.
func TestOpenLogFile_Validation(t *testing.T) {
	t.Parallel()

	if _, err := openLogFile("", "gopls"); err == nil {
		t.Fatal("openLogFile(empty dir) error = nil, want error")
	}
	if _, err := openLogFile(t.TempDir(), ""); err == nil {
		t.Fatal("openLogFile(empty prefix) error = nil, want error")
	}

	dir := t.TempDir()
	path, handle, err := openLogFileWithHandle(dir, "gopls")
	if err != nil {
		t.Fatalf("openLogFileWithHandle(): %v", err)
	}
	t.Cleanup(func() {
		_ = handle.Close()
	})
	if !strings.HasPrefix(filepath.Base(path), "gopls-") {
		t.Fatalf("log file path = %q, want gopls-*", path)
	}
	if _, err := os.Stat(path); err != nil {
		t.Fatalf("stat log file: %v", err)
	}
}

// TestReadWriteMessage_RoundTrip verifies JSON-RPC framing decodes one payload after writeMessage.
func TestReadWriteMessage_RoundTrip(t *testing.T) {
	t.Parallel()

	var buf bytes.Buffer
	if err := writeMessage(&buf, []byte(`{"jsonrpc":"2.0","id":1,"result":{"ok":true}}`)); err != nil {
		t.Fatalf("writeMessage(): %v", err)
	}
	msg, err := readMessage(context.Background(), bufio.NewReader(bytes.NewReader(buf.Bytes())))
	if err != nil {
		t.Fatalf("readMessage(): %v", err)
	}
	if msg.ID == nil || *msg.ID != 1 {
		t.Fatalf("readMessage() id = %#v, want 1", msg.ID)
	}
}

// TestHandleServerRequest_WorkspaceConfiguration verifies server-initiated configuration requests receive empty objects per item.
func TestHandleServerRequest_WorkspaceConfiguration(t *testing.T) {
	t.Parallel()

	var stdout bytes.Buffer
	client := &Client{stdin: nopWriteCloser{Writer: &stdout}}
	id := int64(7)
	msg := rpcMessage{
		ID:     &id,
		Method: "workspace/configuration",
		Params: json.RawMessage(`{"items":[{},{}]}`),
	}
	if err := client.handleServerRequest(context.Background(), msg); err != nil {
		t.Fatalf("handleServerRequest(): %v", err)
	}
	if got := stdout.String(); !strings.Contains(got, `"id":7`) || !strings.Contains(got, `"result":[{},{}]`) {
		t.Fatalf("workspace/configuration response = %q", got)
	}
}

// TestPackageHelpers verifies build-constraint and module/package parsing helpers return stable metadata.
func TestPackageHelpers(t *testing.T) {
	t.Parallel()

	dir := t.TempDir()
	modPath := filepath.Join(dir, "go.mod")
	mainPath := filepath.Join(dir, "pkg", "main.go")
	if err := os.MkdirAll(filepath.Dir(mainPath), 0o700); err != nil {
		t.Fatalf("mkdir pkg: %v", err)
	}
	if err := os.WriteFile(modPath, []byte("module example.com/test\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(mainPath, []byte("package sample\n"), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}

	modulePath, goVersion, err := moduleInfoFromGoMod(modPath)
	if err != nil {
		t.Fatalf("moduleInfoFromGoMod(): %v", err)
	}
	if modulePath != "example.com/test" || goVersion != "1.26.0" {
		t.Fatalf("moduleInfoFromGoMod() = (%q, %q)", modulePath, goVersion)
	}

	root, err := moduleRootFromPath(mainPath)
	if err != nil {
		t.Fatalf("moduleRootFromPath(): %v", err)
	}
	if root != dir {
		t.Fatalf("moduleRootFromPath() = %q, want %q", root, dir)
	}

	name, err := packageNameFromFile(mainPath)
	if err != nil {
		t.Fatalf("packageNameFromFile(): %v", err)
	}
	if name != "sample" {
		t.Fatalf("packageNameFromFile() = %q, want sample", name)
	}

	info, err := packageInfoFromModuleRoot(mainPath)
	if err != nil {
		t.Fatalf("packageInfoFromModuleRoot(): %v", err)
	}
	if info.ImportPath != "example.com/test/pkg" || info.Name != "sample" || info.GoVersion != "1.26.0" {
		t.Fatalf("packageInfoFromModuleRoot() = %#v", info)
	}

	if !isBuildConstraintError(errors.New("build constraints exclude all go files in /tmp/repo")) {
		t.Fatal("expected build-constraint detection")
	}
	if isBuildConstraintError(errors.New("plain load failure")) {
		t.Fatal("did not expect non-build failure to match")
	}
}

// TestPackageLoadError verifies package load errors collapse into one joined error string.
func TestPackageLoadError(t *testing.T) {
	t.Parallel()

	if err := packageLoadError(nil); err == nil {
		t.Fatal("packageLoadError(nil) error = nil, want error")
	}
	pkg := &packages.Package{Errors: []packages.Error{{Msg: "first"}, {Msg: "second"}}}
	err := packageLoadError(pkg)
	if err == nil || !strings.Contains(err.Error(), "-: first; -: second") {
		t.Fatalf("packageLoadError() = %v, want joined message", err)
	}
}

// TestClient_Notify_WritesFramedMessage verifies notifications emit one valid JSON-RPC frame.
func TestClient_Notify_WritesFramedMessage(t *testing.T) {
	t.Parallel()

	var sink bytes.Buffer
	client := &Client{stdin: nopWriteCloser{Writer: &sink}}
	if err := client.notify(context.Background(), "initialized", map[string]any{"ok": true}); err != nil {
		t.Fatalf("notify(): %v", err)
	}
	raw := sink.String()
	if !strings.Contains(raw, "Content-Length:") || !strings.Contains(raw, `"method":"initialized"`) {
		t.Fatalf("notify() payload = %q", raw)
	}
}

// TestClient_Call_DecodesResponse verifies request framing and response decoding for one happy-path RPC call.
func TestClient_Call_DecodesResponse(t *testing.T) {
	t.Parallel()

	var stdin bytes.Buffer
	var stdout bytes.Buffer
	if err := writeMessage(&stdout, []byte(`{"jsonrpc":"2.0","id":1,"result":{"value":"ok"}}`)); err != nil {
		t.Fatalf("writeMessage(): %v", err)
	}
	client := &Client{
		stdin:  nopWriteCloser{Writer: &stdin},
		stdout: bufio.NewReader(bytes.NewReader(stdout.Bytes())),
	}

	var result struct {
		Value string `json:"value"`
	}
	if err := client.call(context.Background(), "workspace/symbol", map[string]any{"query": "ok"}, &result); err != nil {
		t.Fatalf("call(): %v", err)
	}
	if result.Value != "ok" {
		t.Fatalf("call() result = %#v, want decoded value", result)
	}
	if got := stdin.String(); !strings.Contains(got, `"method":"workspace/symbol"`) {
		t.Fatalf("call() request payload = %q", got)
	}
}

// TestClient_Call_HandlesServerRequestBeforeResponse verifies call services gopls-initiated requests without deadlocking the response path.
func TestClient_Call_HandlesServerRequestBeforeResponse(t *testing.T) {
	t.Parallel()

	var stdin bytes.Buffer
	var stdout bytes.Buffer
	if err := writeMessage(&stdout, []byte(`{"jsonrpc":"2.0","id":99,"method":"workspace/configuration","params":{"items":[{}]}}`)); err != nil {
		t.Fatalf("write server request: %v", err)
	}
	if err := writeMessage(&stdout, []byte(`{"jsonrpc":"2.0","id":1,"result":{"value":"after-server-request"}}`)); err != nil {
		t.Fatalf("write response: %v", err)
	}
	client := &Client{
		stdin:  nopWriteCloser{Writer: &stdin},
		stdout: bufio.NewReader(bytes.NewReader(stdout.Bytes())),
	}

	var result struct {
		Value string `json:"value"`
	}
	if err := client.call(context.Background(), "workspace/symbol", map[string]any{"query": "value"}, &result); err != nil {
		t.Fatalf("call(): %v", err)
	}
	if result.Value != "after-server-request" {
		t.Fatalf("call() result = %#v, want follow-up response", result)
	}
	payload := stdin.String()
	if !strings.Contains(payload, `"id":99`) || !strings.Contains(payload, `"result":[{}]`) {
		t.Fatalf("call() server-response payload = %q", payload)
	}
}

// TestClient_PackageInfo_UsesGoPackages verifies the package metadata path resolves active-file module info.
func TestClient_PackageInfo_UsesGoPackages(t *testing.T) {
	t.Parallel()

	dir := t.TempDir()
	pkgDir := filepath.Join(dir, "pkg")
	if err := os.MkdirAll(pkgDir, 0o700); err != nil {
		t.Fatalf("mkdir pkg: %v", err)
	}
	if err := os.WriteFile(filepath.Join(dir, "go.mod"), []byte("module example.com/test\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	filePath := filepath.Join(pkgDir, "main.go")
	if err := os.WriteFile(filePath, []byte("package sample\n\nfunc Hello() {}\n"), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}

	client := &Client{env: os.Environ()}
	info, err := client.PackageInfo(context.Background(), fileURI(filePath))
	if err != nil {
		t.Fatalf("PackageInfo(): %v", err)
	}
	if info.ImportPath != "example.com/test/pkg" || info.Name != "sample" || info.ModulePath != "example.com/test" {
		t.Fatalf("PackageInfo() = %#v", info)
	}
}

// TestPackageInfoFromPath_BuildConstraintFile verifies inactive build-tagged files still resolve stable metadata without failing.
func TestPackageInfoFromPath_BuildConstraintFile(t *testing.T) {
	t.Parallel()

	dir := t.TempDir()
	pkgDir := filepath.Join(dir, "pkg")
	if err := os.MkdirAll(pkgDir, 0o700); err != nil {
		t.Fatalf("mkdir pkg: %v", err)
	}
	if err := os.WriteFile(filepath.Join(dir, "go.mod"), []byte("module example.com/test\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	filePath := filepath.Join(pkgDir, "win.go")
	if err := os.WriteFile(filePath, []byte("//go:build windows\n\npackage sample\n"), 0o600); err != nil {
		t.Fatalf("write win.go: %v", err)
	}

	info, err := packageInfoFromPath(context.Background(), filePath, os.Environ())
	if err != nil {
		t.Fatalf("packageInfoFromPath(): %v", err)
	}
	if info.Name != "sample" {
		t.Fatalf("packageInfoFromPath() name = %q, want sample", info.Name)
	}
	if info.ImportPath != "example.com/test/pkg" {
		t.Fatalf("packageInfoFromPath() import path = %q, want module path", info.ImportPath)
	}
	if info.ModulePath != "" && info.ModulePath != "example.com/test" {
		t.Fatalf("packageInfoFromPath() = %#v", info)
	}
}

// TestPackageInfoFromPath_CanonicalizesRootMainPackage verifies repo-root package main files do not persist
// the synthetic go/packages command-line-arguments identity.
func TestPackageInfoFromPath_CanonicalizesRootMainPackage(t *testing.T) {
	t.Parallel()

	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "go.mod"), []byte("module example.com/test\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	filePath := filepath.Join(dir, "magefile.go")
	if err := os.WriteFile(filePath, []byte("//go:build mage\n\npackage main\n"), 0o600); err != nil {
		t.Fatalf("write magefile.go: %v", err)
	}

	info, err := packageInfoFromPath(context.Background(), filePath, os.Environ())
	if err != nil {
		t.Fatalf("packageInfoFromPath(): %v", err)
	}
	if info.ImportPath != "example.com/test" {
		t.Fatalf("packageInfoFromPath() import path = %q, want example.com/test", info.ImportPath)
	}
	if info.Name != "main" {
		t.Fatalf("packageInfoFromPath() name = %q, want main", info.Name)
	}
	if info.ModulePath != "example.com/test" {
		t.Fatalf("packageInfoFromPath() module path = %q, want example.com/test", info.ModulePath)
	}
}

// TestPackageFilesForInfo_Variants verifies package file selection prefers compiled files and falls back to GoFiles.
func TestPackageFilesForInfo_Variants(t *testing.T) {
	t.Parallel()

	if got := packageFilesForInfo(nil); got != nil {
		t.Fatalf("packageFilesForInfo(nil) = %v, want nil", got)
	}

	compiled := packageFilesForInfo(&packages.Package{
		CompiledGoFiles: []string{"compiled.go"},
		GoFiles:         []string{"source.go"},
	})
	if len(compiled) != 1 || compiled[0] != "compiled.go" {
		t.Fatalf("packageFilesForInfo(compiled) = %v, want [compiled.go]", compiled)
	}

	fallback := packageFilesForInfo(&packages.Package{
		GoFiles: []string{"source.go"},
	})
	if len(fallback) != 1 || fallback[0] != "source.go" {
		t.Fatalf("packageFilesForInfo(fallback) = %v, want [source.go]", fallback)
	}
}

// TestClient_DidOpen_TracksOpenAndChange verifies the client emits didOpen once and didChange after content changes.
func TestClient_DidOpen_TracksOpenAndChange(t *testing.T) {
	t.Parallel()

	dir := t.TempDir()
	filePath := filepath.Join(dir, "main.go")
	if err := os.WriteFile(filePath, []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}

	var sink bytes.Buffer
	client := &Client{
		stdin:    nopWriteCloser{Writer: &sink},
		opened:   make(map[string]bool),
		content:  make(map[string][]byte),
		versions: make(map[string]int),
	}
	uri := fileURI(filePath)
	if err := client.didOpen(context.Background(), uri); err != nil {
		t.Fatalf("didOpen(first): %v", err)
	}
	if got := sink.String(); !strings.Contains(got, "textDocument/didOpen") {
		t.Fatalf("didOpen(first) payload = %q", got)
	}

	if err := os.WriteFile(filePath, []byte("package changed\n"), 0o600); err != nil {
		t.Fatalf("rewrite main.go: %v", err)
	}
	sink.Reset()
	if err := client.didOpen(context.Background(), uri); err != nil {
		t.Fatalf("didOpen(change): %v", err)
	}
	if got := sink.String(); !strings.Contains(got, "textDocument/didChange") {
		t.Fatalf("didOpen(change) payload = %q", got)
	}
}

// TestClient_Call_ErrorAndDecodePaths verifies server error payloads and malformed JSON both surface as call failures.
func TestClient_Call_ErrorAndDecodePaths(t *testing.T) {
	t.Parallel()

	for _, tc := range []struct {
		name string
		raw  string
	}{
		{name: "server error", raw: `{"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"boom"}}`},
		{name: "decode error", raw: `{"jsonrpc":"2.0","id":1,"result":"not-an-object"}`},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var stdin bytes.Buffer
			var stdout bytes.Buffer
			if err := writeMessage(&stdout, []byte(tc.raw)); err != nil {
				t.Fatalf("writeMessage(): %v", err)
			}
			client := &Client{
				stdin:  nopWriteCloser{Writer: &stdin},
				stdout: bufio.NewReader(bytes.NewReader(stdout.Bytes())),
			}

			var result struct {
				Value string `json:"value"`
			}
			if err := client.call(context.Background(), "workspace/symbol", nil, &result); err == nil {
				t.Fatal("call() error = nil, want failure")
			}
		})
	}
}

// TestClient_CallAndNotify_MarshalErrors verifies non-serializable params fail before any transport write.
func TestClient_CallAndNotify_MarshalErrors(t *testing.T) {
	t.Parallel()

	client := &Client{
		stdin:  nopWriteCloser{Writer: &bytes.Buffer{}},
		stdout: bufio.NewReader(strings.NewReader("")),
	}
	if err := client.call(context.Background(), "workspace/symbol", map[string]any{"bad": make(chan int)}, nil); err == nil {
		t.Fatal("call(marshal failure) error = nil, want error")
	}
	if err := client.notify(context.Background(), "initialized", map[string]any{"bad": make(chan int)}); err == nil {
		t.Fatal("notify(marshal failure) error = nil, want error")
	}
}

// TestRespondAndHelpers_ErrorPaths verifies response framing and small helper edge cases.
func TestRespondAndHelpers_ErrorPaths(t *testing.T) {
	t.Parallel()

	var sink bytes.Buffer
	client := &Client{stdin: nopWriteCloser{Writer: &sink}}
	if err := client.respond(5, map[string]any{"ok": true}, nil); err != nil {
		t.Fatalf("respond(): %v", err)
	}
	if got := sink.String(); !strings.Contains(got, `"id":5`) || !strings.Contains(got, `"ok":true`) {
		t.Fatalf("respond() payload = %q", got)
	}

	if _, err := uriToPath("://bad-uri"); err == nil {
		t.Fatal("uriToPath(bad) error = nil, want error")
	}
	if _, err := (*Client)(nil).contentForURI("file:///tmp/main.go"); err == nil {
		t.Fatal("nil client contentForURI() error = nil, want error")
	}
}

// TestParseLocation_Variants verifies definition payloads accept location lists and location links.
func TestParseLocation_Variants(t *testing.T) {
	t.Parallel()

	loc, err := parseLocation(json.RawMessage(`[{"uri":"file:///tmp/a.go","range":{"start":{"line":1,"character":2},"end":{"line":1,"character":3}}}]`))
	if err != nil {
		t.Fatalf("parseLocation(list): %v", err)
	}
	if loc.URI != "file:///tmp/a.go" {
		t.Fatalf("parseLocation(list) URI = %q, want file:///tmp/a.go", loc.URI)
	}

	loc, err = parseLocation(json.RawMessage(`[{"targetUri":"file:///tmp/link.go","targetRange":{"start":{"line":4,"character":5},"end":{"line":4,"character":9}}}]`))
	if err != nil {
		t.Fatalf("parseLocation(link): %v", err)
	}
	if loc.URI != "file:///tmp/link.go" || loc.Range.Start.Line != 4 {
		t.Fatalf("parseLocation(link) = %#v, want target URI/range", loc)
	}
}

// TestParseLocation_Unsupported verifies malformed payloads still fail loudly.
func TestParseLocation_Unsupported(t *testing.T) {
	t.Parallel()

	if _, err := parseLocation(json.RawMessage(`{"unexpected":true}`)); err == nil {
		t.Fatal("parseLocation(unsupported) error = nil, want error")
	}
	if _, err := parseLocations(json.RawMessage(`{"unexpected":true}`)); err == nil {
		t.Fatal("parseLocations(unsupported) error = nil, want error")
	}
}

// TestReadMessage_Errors verifies malformed JSON-RPC frames fail with useful errors.
func TestReadMessage_Errors(t *testing.T) {
	t.Parallel()

	if _, err := readMessage(context.Background(), bufio.NewReader(strings.NewReader("Header: nope\r\n\r\n"))); err == nil {
		t.Fatal("readMessage(missing content length) error = nil, want error")
	}
	if _, err := readMessage(context.Background(), bufio.NewReader(strings.NewReader("Content-Length: nope\r\n\r\n"))); err == nil {
		t.Fatal("readMessage(invalid length) error = nil, want error")
	}
}

// TestHandleServerRequest_EdgeCases verifies nil clients and notifications without IDs are safely ignored or rejected.
func TestHandleServerRequest_EdgeCases(t *testing.T) {
	t.Parallel()

	if err := (*Client)(nil).handleServerRequest(context.Background(), rpcMessage{}); err == nil {
		t.Fatal("nil client handleServerRequest() error = nil, want error")
	}

	client := &Client{stdin: nopWriteCloser{Writer: &bytes.Buffer{}}}
	if err := client.handleServerRequest(context.Background(), rpcMessage{Method: "workspace/configuration"}); err != nil {
		t.Fatalf("handleServerRequest(no id): %v", err)
	}
}

// TestModuleAndPackageHelpers_ErrorPaths verifies helper functions preserve missing-input failures.
func TestModuleAndPackageHelpers_ErrorPaths(t *testing.T) {
	t.Parallel()

	dir := t.TempDir()
	filePath := filepath.Join(dir, "main.go")
	if err := os.WriteFile(filePath, []byte("package nope\n"), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}

	if _, err := moduleRootFromPath(filePath); err == nil {
		t.Fatal("moduleRootFromPath(no go.mod) error = nil, want error")
	}
	if _, _, err := moduleInfoFromGoMod(filePath); err == nil {
		t.Fatal("moduleInfoFromGoMod(non-go.mod) error = nil, want error")
	}

	badPackageFile := filepath.Join(dir, "empty.go")
	if err := os.WriteFile(badPackageFile, []byte("// no package here\n"), 0o600); err != nil {
		t.Fatalf("write empty.go: %v", err)
	}
	if _, err := packageNameFromFile(badPackageFile); err == nil {
		t.Fatal("packageNameFromFile(no package) error = nil, want error")
	}
}

// TestSmallParserAndHelperEdges covers a few remaining negative branches in the low-level helpers.
func TestSmallParserAndHelperEdges(t *testing.T) {
	t.Parallel()

	if _, err := parseHoverContents(json.RawMessage(`{"contents":`)); err == nil {
		t.Fatal("parseHoverContents(invalid json) error = nil, want error")
	}
	if !isInactiveFileError(errors.New("build constraints exclude all go files")) {
		t.Fatal("expected inactive-file helper to match build-constraint error")
	}
	if isInactiveFileError(errors.New("plain failure")) {
		t.Fatal("did not expect unrelated error to match inactive-file helper")
	}
	if err := packageLoadError(&packages.Package{}); err != nil {
		t.Fatalf("packageLoadError(no errors) = %v, want nil", err)
	}
	if _, err := readMessage(context.Background(), bufio.NewReader(strings.NewReader("Content-Length: 2\r\n\r\n{"))); err == nil {
		t.Fatal("readMessage(short body) error = nil, want error")
	}
}

// TestRemainingHelperBranches covers a few final parser/debug branches that should stay stable.
func TestRemainingHelperBranches(t *testing.T) {
	t.Parallel()

	if _, err := readMessage(context.Background(), bufio.NewReader(strings.NewReader("Content-Length: 9\r\n\r\nnot-json!"))); err == nil {
		t.Fatal("readMessage(invalid json) error = nil, want error")
	}
	if got := hoverContentsToString(123); got != "" {
		t.Fatalf("hoverContentsToString(unknown) = %q, want empty", got)
	}
	if shouldSuppressRequestDebug("other message", "workspace/symbol", errors.New("no package metadata for file x.go")) {
		t.Fatal("did not expect unrelated request debug message/method to be suppressed")
	}
}

// TestRPCResponseBranches verifies alternate response helpers still emit framed JSON for error responses and capability requests.
func TestRPCResponseBranches(t *testing.T) {
	t.Parallel()

	var sink bytes.Buffer
	client := &Client{stdin: nopWriteCloser{Writer: &sink}}
	id := int64(11)
	if err := client.handleServerRequest(context.Background(), rpcMessage{ID: &id, Method: "client/registerCapability"}); err != nil {
		t.Fatalf("handleServerRequest(register): %v", err)
	}
	if got := sink.String(); !strings.Contains(got, `"id":11`) || !strings.Contains(got, `"result":null`) {
		t.Fatalf("handleServerRequest(register) payload = %q", got)
	}

	sink.Reset()
	if err := client.respond(12, nil, &rpcError{Code: -32000, Message: "boom"}); err != nil {
		t.Fatalf("respond(error): %v", err)
	}
	if got := sink.String(); !strings.Contains(got, `"id":12`) || !strings.Contains(got, `"error":{"code":-32000,"message":"boom"}`) {
		t.Fatalf("respond(error) payload = %q", got)
	}
}

// TestZeroInputBranches verifies nil-or-empty helper inputs stay non-fatal.
func TestZeroInputBranches(t *testing.T) {
	t.Parallel()

	locations, err := parseLocations(nil)
	if err != nil || locations != nil {
		t.Fatalf("parseLocations(nil) = (%#v, %v), want (nil, nil)", locations, err)
	}
	doc, err := parseHoverContents(nil)
	if err != nil || doc != "" {
		t.Fatalf("parseHoverContents(nil) = (%q, %v), want empty nil", doc, err)
	}
	if isBuildConstraintError(nil) {
		t.Fatal("did not expect nil error to match build-constraint helper")
	}
}

type nopWriteCloser struct {
	io.Writer
}

func (n nopWriteCloser) Close() error {
	return nil
}
