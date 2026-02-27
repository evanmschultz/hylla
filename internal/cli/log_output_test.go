// Package cli wires CLI commands to application services.
package cli

import (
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
