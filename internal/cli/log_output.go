// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
)

// CombineLogOutputs tees log output to primary and an optional file path.
func CombineLogOutputs(primary io.Writer, logFilePath string) (io.Writer, io.Closer, error) {
	logFilePath = strings.TrimSpace(logFilePath)
	if logFilePath == "" {
		return primary, nil, nil
	}
	resolved, err := resolveLogFilePath(logFilePath)
	if err != nil {
		return nil, nil, err
	}
	if err := os.MkdirAll(filepath.Dir(resolved), 0o755); err != nil {
		return nil, nil, fmt.Errorf("create log dir: %w", err)
	}
	file, err := os.OpenFile(resolved, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		return nil, nil, fmt.Errorf("open log file: %w", err)
	}
	if primary == nil {
		return file, file, nil
	}
	return io.MultiWriter(primary, file), file, nil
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
