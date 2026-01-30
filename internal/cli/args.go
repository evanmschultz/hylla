// Package cli wires CLI commands to application services.
package cli

import (
	"flag"
	"fmt"
	"io"
	"strings"

	"github.com/evanmschultz/hylla/internal/ports"
)

// globalOptions captures CLI flags that apply to all commands.
type globalOptions struct {
	ConfigPath string
	LogLevel   string
}

// parseGlobalArgs parses global CLI flags and returns remaining args.
func parseGlobalArgs(args []string) (globalOptions, []string, error) {
	var options globalOptions
	fs := flag.NewFlagSet("hylla", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.StringVar(&options.ConfigPath, "config", "", "Path to a config file (unused)")
	fs.StringVar(&options.LogLevel, "log-level", "", "Log level (debug, info, warn, error)")
	if err := fs.Parse(args); err != nil {
		return globalOptions{}, nil, err
	}
	return options, fs.Args(), nil
}

// applyLogLevel updates the logger level if a value is provided.
func applyLogLevel(logger ports.Logger, value string) error {
	if logger == nil {
		return fmt.Errorf("logger is nil")
	}
	level := strings.TrimSpace(strings.ToLower(value))
	if level == "" {
		return nil
	}
	switch level {
	case "debug":
		logger.SetLevel(ports.LogLevelDebug)
	case "info":
		logger.SetLevel(ports.LogLevelInfo)
	case "warn", "warning":
		logger.SetLevel(ports.LogLevelWarn)
	case "error":
		logger.SetLevel(ports.LogLevelError)
	default:
		return fmt.Errorf("unknown log level %q", value)
	}
	return nil
}
