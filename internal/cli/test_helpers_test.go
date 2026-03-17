// Package cli provides shared test helpers.
package cli

import (
	"context"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/structural"
	"github.com/evanmschultz/hylla/internal/ports"
)

// stubLogger is a minimal logger for tests.
type stubLogger struct {
	level ports.LogLevel
}

// Debug logs a debug-level message.
func (l *stubLogger) Debug(string, ...any) {}

// Info logs an info-level message.
func (l *stubLogger) Info(string, ...any) {}

// Warn logs a warning-level message.
func (l *stubLogger) Warn(string, ...any) {}

// Error logs an error-level message.
func (l *stubLogger) Error(string, ...any) {}

// With returns the logger with additional context.
func (l *stubLogger) With(...any) ports.Logger { return l }

// SetLevel updates the log level.
func (l *stubLogger) SetLevel(level ports.LogLevel) { l.level = level }

// SetReportTimestamp toggles timestamp emission.
func (l *stubLogger) SetReportTimestamp(bool) {}

// SetReportCaller toggles caller reporting.
func (l *stubLogger) SetReportCaller(bool) {}

// SetTimeFormat sets the timestamp layout.
func (l *stubLogger) SetTimeFormat(string) {}

// SetPrefix changes the log line prefix.
func (l *stubLogger) SetPrefix(string) {}

// contextBackground returns a background context for tests.
func contextBackground() context.Context {
	return context.Background()
}

// structuralRequest returns a minimal structural request for tests.
func structuralRequest() structural.Request {
	return structural.Request{
		ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
		RunID:       "run",
		Version:     core.VersionInterval{Start: 1, End: 2},
		Commit:      "commit",
	}
}

// defaultTestConfig returns a baseline config for tests.
func defaultTestConfig() core.Config {
	config := core.DefaultConfig()
	if config.Dgraph.Addr == "" {
		config.Dgraph.Addr = "localhost:9080"
	}
	return config
}
