// Package cli provides the Hylla command-line workflows.
package cli

import "github.com/evanmschultz/hylla/internal/core"

// enableDeepGoplsDebugLogging reports whether deep gopls tracing/logfile diagnostics should be enabled.
func enableDeepGoplsDebugLogging(config core.Config) bool {
	return config.LSP.DebugLogging
}
