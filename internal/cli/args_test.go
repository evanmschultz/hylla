// Package cli provides tests for global CLI args and log level helpers.
package cli

import (
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/ports"
)

// TestParseGlobalArgs verifies flag parsing and remaining args.
func TestParseGlobalArgs(t *testing.T) {
	options, remaining, err := ParseGlobalArgs([]string{
		"--config", "config.toml",
		"--log-file", "/tmp/hylla.log",
		"--log-level", "debug",
		"--dgraph-addr", "localhost:9080",
		"--tmp-dir", "/tmp/hylla",
		"inspect",
	})
	if err != nil {
		t.Fatalf("parse args: %v", err)
	}
	if options.ConfigPath != "config.toml" {
		t.Fatalf("expected config path, got %q", options.ConfigPath)
	}
	if options.LogLevel != "debug" {
		t.Fatalf("expected log level, got %q", options.LogLevel)
	}
	if options.LogFile != "/tmp/hylla.log" {
		t.Fatalf("expected log file, got %q", options.LogFile)
	}
	if options.DgraphAddr != "localhost:9080" {
		t.Fatalf("expected dgraph addr, got %q", options.DgraphAddr)
	}
	if options.TempDir != "/tmp/hylla" {
		t.Fatalf("expected temp dir, got %q", options.TempDir)
	}
	if len(remaining) != 1 || remaining[0] != "inspect" {
		t.Fatalf("expected remaining inspect arg, got %v", remaining)
	}
}

// TestParseGlobalArgs_MCPFlags verifies MCP discovery flags.
func TestParseGlobalArgs_MCPFlags(t *testing.T) {
	options, remaining, err := ParseGlobalArgs([]string{
		"--mcp-discover-repo-graph=true",
		"--mcp-discover-local-graphs=false",
		"--mcp-local-graph-path", "/tmp/repo-a",
		"--mcp-local-graph-path", "/tmp/repo-b",
		"mcp",
	})
	if err != nil {
		t.Fatalf("parse args: %v", err)
	}
	if options.MCPDiscoverRepoGraph == nil || !*options.MCPDiscoverRepoGraph {
		t.Fatalf("expected repo discovery enabled")
	}
	if options.MCPDiscoverLocalGraphs == nil || *options.MCPDiscoverLocalGraphs {
		t.Fatalf("expected local discovery disabled")
	}
	if len(options.MCPLocalGraphPaths) != 2 {
		t.Fatalf("expected 2 local graph paths, got %v", options.MCPLocalGraphPaths)
	}
	if len(remaining) != 1 || remaining[0] != "mcp" {
		t.Fatalf("expected remaining mcp arg, got %v", remaining)
	}
}

// TestParseGlobalArgs_MCPFlagsInvalid verifies invalid boolean flags are rejected.
func TestParseGlobalArgs_MCPFlagsInvalid(t *testing.T) {
	if _, _, err := ParseGlobalArgs([]string{"--mcp-discover-repo-graph=maybe"}); err == nil {
		t.Fatalf("expected error for invalid repo discovery flag")
	}
	if _, _, err := ParseGlobalArgs([]string{"--mcp-discover-local-graphs=maybe"}); err == nil {
		t.Fatalf("expected error for invalid local discovery flag")
	}
}

// TestParseGlobalArgs_Help verifies help is routed to Cobra.
func TestParseGlobalArgs_Help(t *testing.T) {
	options, remaining, err := ParseGlobalArgs([]string{"--help"})
	if err != nil {
		t.Fatalf("parse args: %v", err)
	}
	if options.ConfigPath != "" || options.LogLevel != "" || options.LogFile != "" || options.DgraphAddr != "" {
		t.Fatalf("expected empty options on help, got %+v", options)
	}
	if len(remaining) != 1 || remaining[0] != "--help" {
		t.Fatalf("expected remaining --help, got %v", remaining)
	}
}

// TestNormalizeHelpArgs verifies help aliases and flags normalize to Cobra's canonical help command.
func TestNormalizeHelpArgs(t *testing.T) {
	cases := []struct {
		name string
		args []string
		want []string
	}{
		{name: "root alias", args: []string{"h", "inspect"}, want: []string{"help", "inspect"}},
		{name: "root help flag", args: []string{"--help"}, want: []string{"help"}},
		{name: "subcommand help flag", args: []string{"inspect", "--help"}, want: []string{"help", "inspect"}},
		{name: "nested help flag", args: []string{"update-policy", "set", "--help"}, want: []string{"help", "update-policy", "set"}},
		{name: "subcommand help alias", args: []string{"mcp", "h"}, want: []string{"help", "mcp"}},
		{name: "subcommand help command", args: []string{"mcp", "help"}, want: []string{"help", "mcp"}},
		{name: "nested help alias", args: []string{"update-policy", "set", "h"}, want: []string{"help", "update-policy", "set"}},
		{name: "runtime nested help alias", args: []string{"dgraph", "start", "h"}, want: []string{"help", "dgraph", "start"}},
	}
	for _, testCase := range cases {
		got := NormalizeHelpArgs(testCase.args)
		if strings.Join(got, "\x00") != strings.Join(testCase.want, "\x00") {
			t.Fatalf("%s: NormalizeHelpArgs(%v) = %v, want %v", testCase.name, testCase.args, got, testCase.want)
		}
	}
}

// TestIsHelpOnlyInvocation verifies help aliases and flags bypass runtime boot.
func TestIsHelpOnlyInvocation(t *testing.T) {
	cases := []struct {
		name string
		args []string
		want bool
	}{
		{name: "root help flag", args: []string{"--help"}, want: true},
		{name: "root help command", args: []string{"help"}, want: true},
		{name: "root help alias", args: []string{"h"}, want: true},
		{name: "subcommand help", args: []string{"inspect", "--help"}, want: true},
		{name: "subcommand help alias", args: []string{"mcp", "h"}, want: true},
		{name: "subcommand help command", args: []string{"mcp", "help"}, want: true},
		{name: "nested help alias", args: []string{"update-policy", "set", "h"}, want: true},
		{name: "runtime nested help alias", args: []string{"dgraph", "start", "h"}, want: true},
		{name: "normal command", args: []string{"inspect"}, want: false},
	}
	for _, testCase := range cases {
		if got := IsHelpOnlyInvocation(testCase.args); got != testCase.want {
			t.Fatalf("%s: IsHelpOnlyInvocation(%v) = %v, want %v", testCase.name, testCase.args, got, testCase.want)
		}
	}
}

// TestApplyLogLevel verifies logger updates and invalid inputs.
func TestApplyLogLevel(t *testing.T) {
	cases := []struct {
		value string
		level ports.LogLevel
	}{
		{value: "debug", level: ports.LogLevelDebug},
		{value: "info", level: ports.LogLevelInfo},
		{value: "warn", level: ports.LogLevelWarn},
		{value: "warning", level: ports.LogLevelWarn},
		{value: "error", level: ports.LogLevelError},
	}
	for _, testCase := range cases {
		logger := &stubLogger{}
		if err := ApplyLogLevel(logger, testCase.value); err != nil {
			t.Fatalf("apply log level %q: %v", testCase.value, err)
		}
		if logger.level != testCase.level {
			t.Fatalf("expected %v for %q, got %v", testCase.level, testCase.value, logger.level)
		}
	}

	if err := ApplyLogLevel(&stubLogger{}, ""); err != nil {
		t.Fatalf("expected no error for empty log level")
	}
	if err := ApplyLogLevel(nil, "debug"); err == nil {
		t.Fatalf("expected error for nil logger")
	}
	if err := ApplyLogLevel(&stubLogger{}, "invalid"); err == nil {
		t.Fatalf("expected error for invalid log level")
	}
}
