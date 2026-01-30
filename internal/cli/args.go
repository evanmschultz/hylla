// Package cli wires CLI commands to application services.
package cli

import (
	"flag"
	"fmt"
	"io"
	"strings"

	"github.com/evanmschultz/hylla/internal/ports"
)

// GlobalOptions captures CLI flags that apply to all commands.
type GlobalOptions struct {
	ConfigPath string
	LogLevel   string
	DgraphAddr string
}

// ParseGlobalArgs parses global CLI flags and returns remaining args.
func ParseGlobalArgs(args []string) (GlobalOptions, []string, error) {
	var options GlobalOptions
	fs := flag.NewFlagSet("hylla", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.StringVar(&options.ConfigPath, "config", "", "Path to a config file")
	fs.StringVar(&options.LogLevel, "log-level", "", "Log level (debug, info, warn, error)")
	fs.StringVar(&options.DgraphAddr, "dgraph-addr", "", "Dgraph gRPC address override")
	if err := fs.Parse(args); err != nil {
		return GlobalOptions{}, nil, err
	}
	return options, fs.Args(), nil
}

// ApplyLogLevel updates the logger level if a value is provided.
func ApplyLogLevel(logger ports.Logger, value string) error {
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
