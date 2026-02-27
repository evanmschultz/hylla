// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"

	"github.com/charmbracelet/x/ansi"
)

// CombineLogOutputs tees log output to primary and an optional file path.
func CombineLogOutputs(primary io.Writer, logFilePath string) (io.Writer, io.Closer, error) {
	file, err := openLogFile(logFilePath)
	if err != nil {
		return nil, nil, err
	}
	if file == nil {
		return primary, nil, nil
	}
	if primary == nil {
		return file, file, nil
	}
	return io.MultiWriter(primary, file), file, nil
}

// CombineInteractiveLogOutputs tees process logs to the primary output and a plain-text file.
func CombineInteractiveLogOutputs(primary io.Writer, logFilePath string) (io.Writer, io.Closer, error) {
	file, err := openLogFile(logFilePath)
	if err != nil {
		return nil, nil, err
	}
	if file == nil {
		return primary, nil, nil
	}
	fileWriter := ansiStrippingWriter{target: file}
	if primary == nil {
		return fileWriter, file, nil
	}
	return io.MultiWriter(primary, fileWriter), file, nil
}

// openLogFile resolves and opens the configured log file path.
func openLogFile(logFilePath string) (*os.File, error) {
	logFilePath = strings.TrimSpace(logFilePath)
	if logFilePath == "" {
		return nil, nil
	}
	resolved, err := resolveLogFilePath(logFilePath)
	if err != nil {
		return nil, err
	}
	if err := os.MkdirAll(filepath.Dir(resolved), 0o755); err != nil {
		return nil, fmt.Errorf("create log dir: %w", err)
	}
	file, err := os.OpenFile(resolved, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		return nil, fmt.Errorf("open log file: %w", err)
	}
	return file, nil
}

// ansiStrippingWriter strips ANSI escape sequences before writing to the target.
type ansiStrippingWriter struct {
	target io.Writer
}

// Write strips ANSI sequences and writes plain text to the target writer.
func (w ansiStrippingWriter) Write(p []byte) (int, error) {
	if w.target == nil {
		return len(p), nil
	}
	plain := ansi.Strip(string(p))
	if _, err := io.WriteString(w.target, plain); err != nil {
		return 0, err
	}
	return len(p), nil
}

// resolveLogFilePath expands and normalizes the log file path.
func resolveLogFilePath(path string) (string, error) {
	path = strings.TrimSpace(path)
	if path == "" {
		return "", fmt.Errorf("log file path is empty")
	}
	if strings.HasPrefix(path, "~"+string(filepath.Separator)) || path == "~" {
		home, err := os.UserHomeDir()
		if err != nil {
			return "", fmt.Errorf("resolve home dir: %w", err)
		}
		if path == "~" {
			path = home
		} else {
			path = filepath.Join(home, strings.TrimPrefix(path, "~"+string(filepath.Separator)))
		}
	}
	if !filepath.IsAbs(path) {
		abs, err := filepath.Abs(path)
		if err != nil {
			return "", fmt.Errorf("resolve absolute path: %w", err)
		}
		path = abs
	}
	return filepath.Clean(path), nil
}
