// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/ports"
)

// GlobalOptions captures CLI flags that apply to all commands.
type GlobalOptions struct {
	ConfigPath string
	LogFile    string
	LogLevel   string
	DgraphAddr string
	TempDir    string
	// MCPDiscoverRepoGraph overrides repo graph discovery.
	MCPDiscoverRepoGraph *bool
	// MCPDiscoverLocalGraphs overrides local graph discovery.
	MCPDiscoverLocalGraphs *bool
	// MCPLocalGraphPaths adds local graph discovery paths.
	MCPLocalGraphPaths []string
}

// NormalizeHelpArgs rewrites supported help aliases and help flags into the canonical Cobra help command form.
func NormalizeHelpArgs(args []string) []string {
	normalized := append([]string{}, args...)
	if len(normalized) == 0 {
		return nil
	}
	if isHelpToken(normalized[0]) {
		normalized[0] = "help"
		return normalized
	}
	if helpIndex := firstHelpFlagIndex(normalized); helpIndex != -1 {
		return append([]string{"help"}, helpCommandPath(normalized[:helpIndex])...)
	}
	if helpIndex := trailingHelpTokenIndex(normalized); helpIndex != -1 {
		return append([]string{"help"}, helpCommandPath(normalized[:helpIndex])...)
	}
	return normalized
}

// IsHelpOnlyInvocation reports whether one arg list only requests Cobra help output.
func IsHelpOnlyInvocation(args []string) bool {
	normalized := NormalizeHelpArgs(args)
	if len(normalized) == 0 {
		return false
	}
	return strings.EqualFold(strings.TrimSpace(normalized[0]), "help")
}

// isHelpToken reports whether one CLI arg is a supported help command token.
func isHelpToken(arg string) bool {
	value := strings.TrimSpace(arg)
	return strings.EqualFold(value, "help") || strings.EqualFold(value, "h")
}

// firstHelpFlagIndex reports the first explicit help-flag position, or -1 when absent.
func firstHelpFlagIndex(args []string) int {
	for index, arg := range args {
		switch strings.TrimSpace(arg) {
		case "--help", "-h":
			return index
		}
	}
	return -1
}

// trailingHelpTokenIndex reports the final help-command token when it appears as a trailing subcommand helper.
func trailingHelpTokenIndex(args []string) int {
	if len(args) == 0 {
		return -1
	}
	lastIndex := len(args) - 1
	if !isHelpToken(args[lastIndex]) {
		return -1
	}
	return lastIndex
}

// helpCommandPath extracts the command path that should receive Cobra help output.
func helpCommandPath(args []string) []string {
	commandPath := make([]string, 0, len(args))
	for _, arg := range args {
		value := strings.TrimSpace(arg)
		if value == "" || strings.HasPrefix(value, "-") {
			break
		}
		commandPath = append(commandPath, value)
	}
	return commandPath
}

// ParseGlobalArgs parses global CLI flags and returns remaining args.
func ParseGlobalArgs(args []string) (GlobalOptions, []string, error) {
	var options GlobalOptions
	remaining := make([]string, 0, len(args))
	for i := 0; i < len(args); i++ {
		arg := args[i]
		if arg == "--" {
			remaining = append(remaining, args[i:]...)
			break
		}
		if strings.HasPrefix(arg, "--config=") {
			options.ConfigPath = strings.TrimSpace(strings.TrimPrefix(arg, "--config="))
			continue
		}
		if arg == "--config" {
			value, ok := nextArgValue(args, &i)
			if !ok {
				remaining = append(remaining, args[i:]...)
				break
			}
			options.ConfigPath = value
			continue
		}
		if strings.HasPrefix(arg, "--log-level=") {
			options.LogLevel = strings.TrimSpace(strings.TrimPrefix(arg, "--log-level="))
			continue
		}
		if strings.HasPrefix(arg, "--log-file=") {
			options.LogFile = strings.TrimSpace(strings.TrimPrefix(arg, "--log-file="))
			continue
		}
		if arg == "--log-level" {
			value, ok := nextArgValue(args, &i)
			if !ok {
				remaining = append(remaining, args[i:]...)
				break
			}
			options.LogLevel = value
			continue
		}
		if arg == "--log-file" {
			value, ok := nextArgValue(args, &i)
			if !ok {
				remaining = append(remaining, args[i:]...)
				break
			}
			options.LogFile = value
			continue
		}
		if strings.HasPrefix(arg, "--dgraph-addr=") {
			options.DgraphAddr = strings.TrimSpace(strings.TrimPrefix(arg, "--dgraph-addr="))
			continue
		}
		if arg == "--dgraph-addr" {
			value, ok := nextArgValue(args, &i)
			if !ok {
				remaining = append(remaining, args[i:]...)
				break
			}
			options.DgraphAddr = value
			continue
		}
		if strings.HasPrefix(arg, "--tmp-dir=") {
			options.TempDir = strings.TrimSpace(strings.TrimPrefix(arg, "--tmp-dir="))
			continue
		}
		if arg == "--tmp-dir" {
			value, ok := nextArgValue(args, &i)
			if !ok {
				remaining = append(remaining, args[i:]...)
				break
			}
			options.TempDir = value
			continue
		}
		if strings.HasPrefix(arg, "--mcp-discover-repo-graph=") {
			value := strings.TrimSpace(strings.TrimPrefix(arg, "--mcp-discover-repo-graph="))
			parsed, err := parseBoolValue(value)
			if err != nil {
				return GlobalOptions{}, nil, fmt.Errorf("mcp-discover-repo-graph: %w", err)
			}
			options.MCPDiscoverRepoGraph = &parsed
			continue
		}
		if arg == "--mcp-discover-repo-graph" {
			value, ok := nextArgValue(args, &i)
			if !ok {
				remaining = append(remaining, args[i:]...)
				break
			}
			parsed, err := parseBoolValue(value)
			if err != nil {
				return GlobalOptions{}, nil, fmt.Errorf("mcp-discover-repo-graph: %w", err)
			}
			options.MCPDiscoverRepoGraph = &parsed
			continue
		}
		if strings.HasPrefix(arg, "--mcp-discover-local-graphs=") {
			value := strings.TrimSpace(strings.TrimPrefix(arg, "--mcp-discover-local-graphs="))
			parsed, err := parseBoolValue(value)
			if err != nil {
				return GlobalOptions{}, nil, fmt.Errorf("mcp-discover-local-graphs: %w", err)
			}
			options.MCPDiscoverLocalGraphs = &parsed
			continue
		}
		if arg == "--mcp-discover-local-graphs" {
			value, ok := nextArgValue(args, &i)
			if !ok {
				remaining = append(remaining, args[i:]...)
				break
			}
			parsed, err := parseBoolValue(value)
			if err != nil {
				return GlobalOptions{}, nil, fmt.Errorf("mcp-discover-local-graphs: %w", err)
			}
			options.MCPDiscoverLocalGraphs = &parsed
			continue
		}
		if strings.HasPrefix(arg, "--mcp-local-graph-path=") {
			value := strings.TrimSpace(strings.TrimPrefix(arg, "--mcp-local-graph-path="))
			if value != "" {
				options.MCPLocalGraphPaths = append(options.MCPLocalGraphPaths, value)
			}
			continue
		}
		if arg == "--mcp-local-graph-path" {
			value, ok := nextArgValue(args, &i)
			if !ok {
				remaining = append(remaining, args[i:]...)
				break
			}
			if value != "" {
				options.MCPLocalGraphPaths = append(options.MCPLocalGraphPaths, value)
			}
			continue
		}

		remaining = append(remaining, arg)
	}
	return options, remaining, nil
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

// nextArgValue returns the next arg value and advances the index when present.
func nextArgValue(args []string, index *int) (string, bool) {
	if index == nil {
		return "", false
	}
	next := *index + 1
	if next >= len(args) {
		return "", false
	}
	*index = next
	return strings.TrimSpace(args[next]), true
}
