// Package cli wires CLI commands to application services.
package cli

import (
	"strings"
	"sync"
)

// logSource exposes log content for interactive and TUI log viewers.
type logSource interface {
	String() string
	ConsumeChanged() bool
}

// logBuffer captures log output for interactive views.
type logBuffer struct {
	mu       sync.Mutex
	lines    []string
	pending  string
	changed  bool
	maxLines int
}

// newLogBuffer allocates a log buffer with a line cap.
func newLogBuffer(maxLines int) *logBuffer {
	if maxLines <= 0 {
		maxLines = 2000
	}
	return &logBuffer{maxLines: maxLines}
}

// Write appends bytes to the log buffer.
func (b *logBuffer) Write(p []byte) (int, error) {
	if b == nil {
		return len(p), nil
	}
	b.mu.Lock()
	defer b.mu.Unlock()

	text := b.pending + string(p)
	parts := strings.Split(text, "\n")
	if len(parts) > 0 {
		b.pending = parts[len(parts)-1]
		parts = parts[:len(parts)-1]
	}
	b.lines = append(b.lines, parts...)
	if b.maxLines > 0 && len(b.lines) > b.maxLines {
		b.lines = b.lines[len(b.lines)-b.maxLines:]
	}
	b.changed = true
	return len(p), nil
}

// String returns the buffered log content.
func (b *logBuffer) String() string {
	if b == nil {
		return ""
	}
	b.mu.Lock()
	defer b.mu.Unlock()

	builder := strings.Builder{}
	for _, line := range b.lines {
		builder.WriteString(line)
		builder.WriteString("\n")
	}
	if b.pending != "" {
		builder.WriteString(b.pending)
	}
	return builder.String()
}

// ConsumeChanged reports whether the buffer changed since last check.
func (b *logBuffer) ConsumeChanged() bool {
	if b == nil {
		return false
	}
	b.mu.Lock()
	defer b.mu.Unlock()

	changed := b.changed
	b.changed = false
	return changed
}
