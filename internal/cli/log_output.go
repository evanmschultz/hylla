// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"io"
	"os"
	"path/filepath"
	"regexp"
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

var processLogFileUnsafeChars = regexp.MustCompile(`[^A-Za-z0-9._-]+`)

// CombineInteractiveProcessLogOutputs tees process logs to the primary writer,
// an optional aggregate writer, the configured aggregate log file, and one
// per-process log file when a log path is configured.
func CombineInteractiveProcessLogOutputs(primary io.Writer, aggregate io.Writer, logFilePath string, processID string) (io.Writer, io.Closer, error) {
	writers := make([]io.Writer, 0, 4)
	if primary != nil {
		writers = append(writers, primary)
	}
	if aggregate != nil {
		writers = append(writers, aggregate)
	}
	closers := make([]io.Closer, 0, 2)
	logFilePath = strings.TrimSpace(logFilePath)
	if logFilePath != "" {
		aggregateFile, err := openLogFile(logFilePath)
		if err != nil {
			return nil, nil, err
		}
		if aggregateFile != nil {
			writers = append(writers, ansiStrippingWriter{target: aggregateFile})
			closers = append(closers, aggregateFile)
		}
		processLogPath, err := resolveProcessLogFilePath(logFilePath, processID)
		if err != nil {
			closeAll(closers)
			return nil, nil, err
		}
		processFile, err := openFreshLogFile(processLogPath)
		if err != nil {
			closeAll(closers)
			return nil, nil, err
		}
		if processFile != nil {
			writers = append(writers, ansiStrippingWriter{target: processFile})
			closers = append(closers, processFile)
		}
	}
	if len(writers) == 0 {
		return io.Discard, multiCloser{}, nil
	}
	return io.MultiWriter(writers...), multiCloser{closers: closers}, nil
}

// CombineInteractiveProcessMirrorOutput mirrors log lines into the primary
// writer and one per-process log file without writing to the aggregate log file.
func CombineInteractiveProcessMirrorOutput(primary io.Writer, logFilePath string, processID string) (io.Writer, io.Closer, error) {
	writers := make([]io.Writer, 0, 2)
	if primary != nil {
		writers = append(writers, primary)
	}
	logFilePath = strings.TrimSpace(logFilePath)
	if logFilePath != "" {
		processLogPath, err := resolveProcessLogFilePath(logFilePath, processID)
		if err != nil {
			return nil, nil, err
		}
		processFile, err := openFreshLogFile(processLogPath)
		if err != nil {
			return nil, nil, err
		}
		if processFile != nil {
			writers = append(writers, ansiStrippingWriter{target: processFile})
			return io.MultiWriter(writers...), processFile, nil
		}
	}
	if len(writers) == 0 {
		return io.Discard, nil, nil
	}
	return io.MultiWriter(writers...), nil, nil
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

// openFreshLogFile resolves and opens one log file path, truncating any prior contents.
func openFreshLogFile(logFilePath string) (*os.File, error) {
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
	file, err := os.OpenFile(resolved, os.O_TRUNC|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		return nil, fmt.Errorf("open fresh log file: %w", err)
	}
	return file, nil
}

// ansiStrippingWriter strips ANSI escape sequences before writing to the target.
type ansiStrippingWriter struct {
	target io.Writer
}

// multiCloser closes a set of resources and returns the first close error.
type multiCloser struct {
	closers []io.Closer
}

// Close releases every registered closer and returns the first encountered error.
func (m multiCloser) Close() error {
	var firstErr error
	for _, closer := range m.closers {
		if closer == nil {
			continue
		}
		if err := closer.Close(); err != nil && firstErr == nil {
			firstErr = err
		}
	}
	return firstErr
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

// closeAll closes a closer slice while ignoring secondary errors.
func closeAll(closers []io.Closer) {
	for _, closer := range closers {
		if closer == nil {
			continue
		}
		_ = closer.Close()
	}
}

// resolveProcessLogFilePath derives one per-process log file path beside the
// configured aggregate log file.
func resolveProcessLogFilePath(logFilePath string, processID string) (string, error) {
	logFilePath, err := resolveProcessLogBasePath(logFilePath)
	if err != nil {
		return "", err
	}
	resolved, err := resolveLogFilePath(logFilePath)
	if err != nil {
		return "", err
	}
	processID = sanitizeProcessLogID(processID)
	if processID == "" {
		processID = "process"
	}
	base := filepath.Base(resolved)
	ext := filepath.Ext(base)
	name := strings.TrimSuffix(base, ext)
	if name == "" {
		name = "hylla"
	}
	processDir := filepath.Join(filepath.Dir(resolved), name+".processes")
	return filepath.Join(processDir, processID+".log"), nil
}

// resolveProcessLogBasePath keeps repo-local .hylla paths anchored at the repo root for process logs.
func resolveProcessLogBasePath(logFilePath string) (string, error) {
	logFilePath = strings.TrimSpace(logFilePath)
	if filepath.IsAbs(logFilePath) {
		return logFilePath, nil
	}
	clean := filepath.Clean(logFilePath)
	if clean != configDirName && !strings.HasPrefix(clean, configDirName+string(filepath.Separator)) {
		return logFilePath, nil
	}
	repoRoot, err := resolveRepoRoot("")
	if err != nil {
		return "", fmt.Errorf("resolve process log repo root: %w", err)
	}
	return filepath.Join(repoRoot, clean), nil
}

// sanitizeProcessLogID normalizes one process identifier for safe log file names.
func sanitizeProcessLogID(processID string) string {
	processID = strings.TrimSpace(processID)
	if processID == "" {
		return ""
	}
	processID = processLogFileUnsafeChars.ReplaceAllString(processID, "-")
	processID = strings.Trim(processID, "-.")
	return processID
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
		abs, absErr := filepath.Abs(path)
		if absErr != nil {
			return "", fmt.Errorf("resolve absolute path: %w", absErr)
		}
		path = abs
	}
	return filepath.Clean(path), nil
}

// resolveConfigRelativePath expands one path relative to the runtime root for one resolved config path.
func resolveConfigRelativePath(configPath string, path string, action string) (string, error) {
	path = strings.TrimSpace(path)
	if path == "" {
		return "", fmt.Errorf("%s: path is empty", strings.TrimSpace(action))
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
	if filepath.IsAbs(path) {
		return filepath.Clean(path), nil
	}
	runtimeRoot, err := runtimeRootForConfigPath(configPath)
	if err != nil {
		return "", err
	}
	return filepath.Join(runtimeRoot, path), nil
}
