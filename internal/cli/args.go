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
	// MCPDiscoverRepoGraph overrides repo graph discovery.
	MCPDiscoverRepoGraph *bool
	// MCPDiscoverLocalGraphs overrides local graph discovery.
	MCPDiscoverLocalGraphs *bool
	// MCPLocalGraphPaths adds local graph discovery paths.
	MCPLocalGraphPaths []string
}

// ParseGlobalArgs parses global CLI flags and returns remaining args.
func ParseGlobalArgs(args []string) (GlobalOptions, []string, error) {
	var options GlobalOptions
	var discoverRepoFlag string
	var discoverLocalFlag string
	fs := flag.NewFlagSet("hylla", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.StringVar(&options.ConfigPath, "config", "", "Path to a config file")
	fs.StringVar(&options.LogLevel, "log-level", "", "Log level (debug, info, warn, error)")
	fs.StringVar(&options.DgraphAddr, "dgraph-addr", "", "Dgraph gRPC address override")
	fs.StringVar(&discoverRepoFlag, "mcp-discover-repo-graph", "", "Enable repo graph discovery (true|false)")
	fs.StringVar(&discoverLocalFlag, "mcp-discover-local-graphs", "", "Enable local graph discovery (true|false)")
	fs.Func("mcp-local-graph-path", "Add a local graph discovery path", func(value string) error {
		value = strings.TrimSpace(value)
		if value != "" {
			options.MCPLocalGraphPaths = append(options.MCPLocalGraphPaths, value)
		}
		return nil
	})
	if err := fs.Parse(args); err != nil {
		return GlobalOptions{}, nil, err
	}
	if discoverRepoFlag != "" {
		parsed, err := parseBoolValue(discoverRepoFlag)
		if err != nil {
			return GlobalOptions{}, nil, fmt.Errorf("mcp-discover-repo-graph: %w", err)
		}
		options.MCPDiscoverRepoGraph = &parsed
	}
	if discoverLocalFlag != "" {
		parsed, err := parseBoolValue(discoverLocalFlag)
		if err != nil {
			return GlobalOptions{}, nil, fmt.Errorf("mcp-discover-local-graphs: %w", err)
		}
		options.MCPDiscoverLocalGraphs = &parsed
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

// parseBoolValue normalizes common boolean strings.
func parseBoolValue(value string) (bool, error) {
	switch strings.TrimSpace(strings.ToLower(value)) {
	case "true", "1", "yes", "y", "on":
		return true, nil
	case "false", "0", "no", "n", "off":
		return false, nil
	default:
		return false, fmt.Errorf("invalid bool value %q", value)
	}
}
