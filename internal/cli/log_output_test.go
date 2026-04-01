// Package cli wires CLI commands to application services.
package cli

import (
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// TestCombineLogOutputs_NoFile verifies passthrough behavior without file output.
func TestCombineLogOutputs_NoFile(t *testing.T) {
	var primary strings.Builder
	writer, closer, err := CombineLogOutputs(&primary, "")
	if err != nil {
		t.Fatalf("combineLogOutputs: %v", err)
	}
	if writer == nil {
		t.Fatalf("expected writer")
	}
	if closer != nil {
		t.Fatalf("expected nil closer")
	}
}

// TestCombineLogOutputs_File verifies file tee output.
func TestCombineLogOutputs_File(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "logs", "hylla.log")
	var primary strings.Builder

	writer, closer, err := CombineLogOutputs(&primary, logPath)
	if err != nil {
		t.Fatalf("combineLogOutputs: %v", err)
	}
	if closer == nil {
		t.Fatalf("expected closer")
	}
	t.Cleanup(func() { _ = closer.Close() })

	if _, err := writer.Write([]byte("line one\n")); err != nil {
		t.Fatalf("write: %v", err)
	}
	content, err := os.ReadFile(logPath)
	if err != nil {
		t.Fatalf("read file: %v", err)
	}
	if !strings.Contains(string(content), "line one") {
		t.Fatalf("expected log file content, got %q", string(content))
	}
	if !strings.Contains(primary.String(), "line one") {
		t.Fatalf("expected primary content, got %q", primary.String())
	}
}

// TestCombineLogOutputs_FileOnly verifies file output works without a primary writer.
func TestCombineLogOutputs_FileOnly(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "hylla.log")

	writer, closer, err := CombineLogOutputs(nil, logPath)
	if err != nil {
		t.Fatalf("combineLogOutputs: %v", err)
	}
	if closer == nil {
		t.Fatalf("expected closer")
	}
	t.Cleanup(func() { _ = closer.Close() })

	if _, err := writer.Write([]byte("file only\n")); err != nil {
		t.Fatalf("write: %v", err)
	}
	content, err := os.ReadFile(logPath)
	if err != nil {
		t.Fatalf("read file: %v", err)
	}
	if !strings.Contains(string(content), "file only") {
		t.Fatalf("expected log file content, got %q", string(content))
	}
}

// TestResolveLogFilePath verifies path expansion and normalization.
func TestResolveLogFilePath(t *testing.T) {
	if _, err := resolveLogFilePath(""); err == nil {
		t.Fatalf("expected error for empty path")
	}
	got, err := resolveLogFilePath("relative.log")
	if err != nil {
		t.Fatalf("resolveLogFilePath: %v", err)
	}
	if !filepath.IsAbs(got) {
		t.Fatalf("expected absolute path, got %q", got)
	}
}

// TestResolveLogFilePath_RelativeHyllaPathUsesRepoRoot verifies repo-local .hylla log paths do not anchor to the package cwd.
func TestResolveLogFilePath_RelativeHyllaPathUsesRepoRoot(t *testing.T) {
	t.Parallel()

	cwd, err := os.Getwd()
	if err != nil {
		t.Fatalf("getwd: %v", err)
	}
	want := filepath.Join(filepath.Clean(filepath.Join(cwd, "..", "..")), ".hylla", "logs", "hylla.log")
	got, err := resolveLogFilePath(filepath.Join(".hylla", "logs", "hylla.log"))
	if err != nil {
		t.Fatalf("resolveLogFilePath: %v", err)
	}
	if got != want {
		t.Fatalf("resolveLogFilePath() = %q, want %q", got, want)
	}
}

// TestResolveLogFilePath_Home verifies home path expansion.
func TestResolveLogFilePath_Home(t *testing.T) {
	got, err := resolveLogFilePath("~")
	if err != nil {
		t.Fatalf("resolveLogFilePath: %v", err)
	}
	home, err := os.UserHomeDir()
	if err != nil {
		t.Fatalf("user home dir: %v", err)
	}
	if got != filepath.Clean(home) {
		t.Fatalf("resolved path = %q, want %q", got, filepath.Clean(home))
	}
}

// TestResolveLogFilePath_HomeSubpath verifies home subpath expansion.
func TestResolveLogFilePath_HomeSubpath(t *testing.T) {
	got, err := resolveLogFilePath(filepath.Join("~", ".hylla", "hylla.log"))
	if err != nil {
		t.Fatalf("resolveLogFilePath: %v", err)
	}
	home, err := os.UserHomeDir()
	if err != nil {
		t.Fatalf("user home dir: %v", err)
	}
	want := filepath.Clean(filepath.Join(home, ".hylla", "hylla.log"))
	if got != want {
		t.Fatalf("resolved path = %q, want %q", got, want)
	}
}

// TestCombineLogOutputs_InvalidPath verifies invalid paths return a descriptive error.
func TestCombineLogOutputs_InvalidPath(t *testing.T) {
	_, _, err := CombineLogOutputs(nil, "bad\x00path")
	if err == nil {
		t.Fatalf("expected error for invalid path")
	}
}

// TestCombineInteractiveLogOutputs_FileStripsANSI verifies file logs persist plain text while primary keeps ANSI.
func TestCombineInteractiveLogOutputs_FileStripsANSI(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "logs", "hylla.log")
	var primary strings.Builder

	writer, closer, err := CombineInteractiveLogOutputs(&primary, logPath)
	if err != nil {
		t.Fatalf("combineInteractiveLogOutputs: %v", err)
	}
	if closer == nil {
		t.Fatalf("expected closer")
	}
	t.Cleanup(func() { _ = closer.Close() })

	line := "prefix \x1b[31mred\x1b[0m value\n"
	if _, err := writer.Write([]byte(line)); err != nil {
		t.Fatalf("write: %v", err)
	}
	if !strings.Contains(primary.String(), "\x1b[31mred\x1b[0m") {
		t.Fatalf("expected ANSI content in primary output, got %q", primary.String())
	}

	content, err := os.ReadFile(logPath)
	if err != nil {
		t.Fatalf("read file: %v", err)
	}
	fileText := string(content)
	if strings.Contains(fileText, "\x1b[") {
		t.Fatalf("expected stripped ANSI in file output, got %q", fileText)
	}
	if !strings.Contains(fileText, "prefix red value") {
		t.Fatalf("expected plain text content in file output, got %q", fileText)
	}
}

// TestCombineInteractiveLogOutputs_FileOnly verifies ANSI stripping still occurs without a primary writer.
func TestCombineInteractiveLogOutputs_FileOnly(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "hylla.log")

	writer, closer, err := CombineInteractiveLogOutputs(nil, logPath)
	if err != nil {
		t.Fatalf("combineInteractiveLogOutputs: %v", err)
	}
	if closer == nil {
		t.Fatalf("expected closer")
	}
	t.Cleanup(func() { _ = closer.Close() })

	if _, err := writer.Write([]byte("\x1b[1mhello\x1b[0m\n")); err != nil {
		t.Fatalf("write: %v", err)
	}
	content, err := os.ReadFile(logPath)
	if err != nil {
		t.Fatalf("read file: %v", err)
	}
	fileText := string(content)
	if strings.Contains(fileText, "\x1b[") {
		t.Fatalf("expected stripped ANSI in file output, got %q", fileText)
	}
	if !strings.Contains(fileText, "hello") {
		t.Fatalf("expected plain text content in file output, got %q", fileText)
	}
}

// TestCombineInteractiveProcessLogOutputs verifies batch-child log fan-out keeps
// child, aggregate, aggregate-file, and per-process-file outputs aligned.
func TestCombineInteractiveProcessLogOutputs(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "logs", "hylla.log")
	var primary strings.Builder
	var aggregate strings.Builder

	writer, closer, err := CombineInteractiveProcessLogOutputs(&primary, &aggregate, logPath, "inspect-02")
	if err != nil {
		t.Fatalf("combineInteractiveProcessLogOutputs: %v", err)
	}
	if closer == nil {
		t.Fatalf("expected closer")
	}
	t.Cleanup(func() { _ = closer.Close() })

	line := "prefix \x1b[32mgreen\x1b[0m value\n"
	if _, err := writer.Write([]byte(line)); err != nil {
		t.Fatalf("write: %v", err)
	}
	if !strings.Contains(primary.String(), "\x1b[32mgreen\x1b[0m") {
		t.Fatalf("expected ANSI content in primary output, got %q", primary.String())
	}
	if !strings.Contains(aggregate.String(), "\x1b[32mgreen\x1b[0m") {
		t.Fatalf("expected ANSI content in aggregate output, got %q", aggregate.String())
	}

	aggregateContent, err := os.ReadFile(logPath)
	if err != nil {
		t.Fatalf("read aggregate file: %v", err)
	}
	if strings.Contains(string(aggregateContent), "\x1b[") {
		t.Fatalf("expected stripped ANSI in aggregate file output, got %q", string(aggregateContent))
	}
	if !strings.Contains(string(aggregateContent), "prefix green value") {
		t.Fatalf("expected plain aggregate file content, got %q", string(aggregateContent))
	}

	processLogPath, err := resolveProcessLogFilePath(logPath, "inspect-02")
	if err != nil {
		t.Fatalf("resolveProcessLogFilePath: %v", err)
	}
	processContent, err := os.ReadFile(processLogPath)
	if err != nil {
		t.Fatalf("read process file: %v", err)
	}
	if strings.Contains(string(processContent), "\x1b[") {
		t.Fatalf("expected stripped ANSI in process file output, got %q", string(processContent))
	}
	if !strings.Contains(string(processContent), "prefix green value") {
		t.Fatalf("expected plain process file content, got %q", string(processContent))
	}
}

// TestResolveProcessLogFilePath verifies process log file placement stays next to
// the configured aggregate log file.
func TestResolveProcessLogFilePath(t *testing.T) {
	got, err := resolveProcessLogFilePath(filepath.Join("~", ".hylla", "logs", "hylla.log"), "inspect/02")
	if err != nil {
		t.Fatalf("resolveProcessLogFilePath: %v", err)
	}
	if !strings.HasSuffix(got, filepath.Join(".hylla", "logs", "hylla.processes", "inspect-02.log")) {
		t.Fatalf("process log path = %q", got)
	}
}

// TestResolveProcessLogFilePath_RelativeHyllaPathUsesRepoRoot verifies per-process logs inherit the repo-root log base.
func TestResolveProcessLogFilePath_RelativeHyllaPathUsesRepoRoot(t *testing.T) {
	t.Parallel()

	cwd, err := os.Getwd()
	if err != nil {
		t.Fatalf("getwd: %v", err)
	}
	want := filepath.Join(filepath.Clean(filepath.Join(cwd, "..", "..")), ".hylla", "logs", "hylla.processes", "inspect-02.log")
	got, err := resolveProcessLogFilePath(filepath.Join(".hylla", "logs", "hylla.log"), "inspect/02")
	if err != nil {
		t.Fatalf("resolveProcessLogFilePath: %v", err)
	}
	if got != want {
		t.Fatalf("resolveProcessLogFilePath() = %q, want %q", got, want)
	}
}

// TestCombineInteractiveProcessMirrorOutput verifies parent-process mirror
// outputs update the live buffer and the parent process log without touching the
// aggregate CLI log file directly.
func TestCombineInteractiveProcessMirrorOutput(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "logs", "hylla.log")
	var primary strings.Builder

	writer, closer, err := CombineInteractiveProcessMirrorOutput(&primary, logPath, "inspect-01")
	if err != nil {
		t.Fatalf("combineInteractiveProcessMirrorOutput: %v", err)
	}
	if closer == nil {
		t.Fatalf("expected closer")
	}
	t.Cleanup(func() { _ = closer.Close() })

	if _, err := writer.Write([]byte("child detail\n")); err != nil {
		t.Fatalf("write: %v", err)
	}
	if got := primary.String(); !strings.Contains(got, "child detail") {
		t.Fatalf("expected primary mirror content, got %q", got)
	}
	processLogPath, err := resolveProcessLogFilePath(logPath, "inspect-01")
	if err != nil {
		t.Fatalf("resolveProcessLogFilePath: %v", err)
	}
	processContent, err := os.ReadFile(processLogPath)
	if err != nil {
		t.Fatalf("read process file: %v", err)
	}
	if !strings.Contains(string(processContent), "child detail") {
		t.Fatalf("expected process file content, got %q", string(processContent))
	}
	if _, err := os.Stat(logPath); !os.IsNotExist(err) {
		t.Fatalf("expected aggregate log file to remain untouched, stat err=%v", err)
	}
}

// TestCombineInteractiveProcessLogOutputs_TruncatesProcessLogOnFreshRun verifies
// reused process ids do not append stale lines into a later run-specific log.
func TestCombineInteractiveProcessLogOutputs_TruncatesProcessLogOnFreshRun(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "logs", "hylla.log")
	processLogPath, err := resolveProcessLogFilePath(logPath, "inspect-02")
	if err != nil {
		t.Fatalf("resolveProcessLogFilePath: %v", err)
	}
	if err := os.MkdirAll(filepath.Dir(processLogPath), 0o755); err != nil {
		t.Fatalf("mkdir process log dir: %v", err)
	}
	if err := os.WriteFile(processLogPath, []byte("stale line\n"), 0o600); err != nil {
		t.Fatalf("write stale process log: %v", err)
	}
	writer, closer, err := CombineInteractiveProcessLogOutputs(io.Discard, io.Discard, logPath, "inspect-02")
	if err != nil {
		t.Fatalf("CombineInteractiveProcessLogOutputs: %v", err)
	}
	t.Cleanup(func() { _ = closer.Close() })
	if _, err := writer.Write([]byte("fresh line\n")); err != nil {
		t.Fatalf("write: %v", err)
	}
	if err := closer.Close(); err != nil {
		t.Fatalf("close: %v", err)
	}
	content, err := os.ReadFile(processLogPath)
	if err != nil {
		t.Fatalf("read process log: %v", err)
	}
	if strings.Contains(string(content), "stale line") {
		t.Fatalf("expected stale content to be truncated, got %q", string(content))
	}
	if !strings.Contains(string(content), "fresh line") {
		t.Fatalf("expected fresh content, got %q", string(content))
	}
}

// TestCombineInteractiveProcessMirrorOutput_TruncatesProcessLogOnFreshRun verifies
// mirror-only process logs also start from a clean file for each fresh run.
func TestCombineInteractiveProcessMirrorOutput_TruncatesProcessLogOnFreshRun(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "logs", "hylla.log")
	processLogPath, err := resolveProcessLogFilePath(logPath, "inspect-01")
	if err != nil {
		t.Fatalf("resolveProcessLogFilePath: %v", err)
	}
	if err := os.MkdirAll(filepath.Dir(processLogPath), 0o755); err != nil {
		t.Fatalf("mkdir process log dir: %v", err)
	}
	if err := os.WriteFile(processLogPath, []byte("old mirror line\n"), 0o600); err != nil {
		t.Fatalf("write stale process log: %v", err)
	}
	writer, closer, err := CombineInteractiveProcessMirrorOutput(io.Discard, logPath, "inspect-01")
	if err != nil {
		t.Fatalf("CombineInteractiveProcessMirrorOutput: %v", err)
	}
	t.Cleanup(func() { _ = closer.Close() })
	if _, err := writer.Write([]byte("new mirror line\n")); err != nil {
		t.Fatalf("write: %v", err)
	}
	if err := closer.Close(); err != nil {
		t.Fatalf("close: %v", err)
	}
	content, err := os.ReadFile(processLogPath)
	if err != nil {
		t.Fatalf("read process log: %v", err)
	}
	if strings.Contains(string(content), "old mirror line") {
		t.Fatalf("expected stale mirror content to be truncated, got %q", string(content))
	}
	if !strings.Contains(string(content), "new mirror line") {
		t.Fatalf("expected new mirror content, got %q", string(content))
	}
}
