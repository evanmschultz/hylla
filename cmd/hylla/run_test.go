// Command hylla is the CLI entrypoint for the Hylla binary.
package main

import (
	"context"
	"errors"
	"io"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/cli"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// stubLogger captures error calls for tests.
type stubLogger struct {
	debugCalls int
	infoCalls  int
	errorCalls int
}

// Debug is a no-op for tests.
func (s *stubLogger) Debug(string, ...any) {
	s.debugCalls++
}

// Info is a no-op for tests.
func (s *stubLogger) Info(string, ...any) {
	s.infoCalls++
}

// Warn is a no-op for tests.
func (s *stubLogger) Warn(string, ...any) {}

// Error records error calls for tests.
func (s *stubLogger) Error(string, ...any) {
	s.errorCalls++
}

// With returns the same stub logger.
func (s *stubLogger) With(...any) ports.Logger {
	return s
}

// SetLevel is a no-op for tests.
func (s *stubLogger) SetLevel(ports.LogLevel) {}

// SetReportTimestamp is a no-op for tests.
func (s *stubLogger) SetReportTimestamp(bool) {}

// SetReportCaller is a no-op for tests.
func (s *stubLogger) SetReportCaller(bool) {}

// SetTimeFormat is a no-op for tests.
func (s *stubLogger) SetTimeFormat(string) {}

// SetPrefix is a no-op for tests.
func (s *stubLogger) SetPrefix(string) {}

// stubRunner records args and returns a configured error.
type stubRunner struct {
	args []string
	err  error
}

// Run records args and returns the configured error.
func (s *stubRunner) Run(_ context.Context, args []string) error {
	s.args = append([]string{}, args...)
	return s.err
}

// TestSchemaPathFromEnv verifies schema path overrides are respected.
func TestSchemaPathFromEnv(t *testing.T) {
	const override = "custom/schema.dql"
	t.Setenv(schemaPathEnv, override)
	got := schemaPathFromEnv()
	if got != override {
		t.Fatalf("schemaPathFromEnv = %q, want %q", got, override)
	}
}

// TestSchemaPathFromEnv_Default verifies the embedded schema path is used when no override is set.
func TestSchemaPathFromEnv_Default(t *testing.T) {
	got := schemaPathFromEnv()
	if got != "" {
		t.Fatalf("schemaPathFromEnv() = %q, want empty override path", got)
	}
}

// TestEmbeddedSchemaText verifies the canonical schema is bundled into the binary.
func TestEmbeddedSchemaText(t *testing.T) {
	got := embeddedSchemaText()
	if !strings.Contains(got, "type") {
		t.Fatalf("embeddedSchemaText() does not look like Dgraph schema: %q", got)
	}
}

// TestRun_Success verifies run wiring on a successful path.
func TestRun_Success(t *testing.T) {
	log := &stubLogger{}
	runner := &stubRunner{}
	deps := runDependencies{
		newLogger: func(io.Writer) ports.Logger { return log },
		parseGlobalArgs: func(args []string) (cli.GlobalOptions, []string, error) {
			return cli.GlobalOptions{}, args, nil
		},
		resolveConfig: func(cli.GlobalOptions) (core.Config, error) {
			return core.Config{}, nil
		},
		applyLogLevel: func(ports.Logger, string) error { return nil },
		loadSchemaFile: func(string) (string, error) {
			return "schema", nil
		},
		newStorage: func(string, string) (ports.StoragePort, error) {
			return nil, nil
		},
		newRunner: func(ports.Logger, ports.StoragePort, core.Config, string, cli.GlobalOptions) cliRunner {
			return runner
		},
		schemaPath: func() string { return "schema" },
	}
	if err := run(context.Background(), []string{"inspect"}, deps); err != nil {
		t.Fatalf("run: %v", err)
	}
	if len(runner.args) != 1 || runner.args[0] != "inspect" {
		t.Fatalf("expected runner args to include inspect, got %v", runner.args)
	}
	if log.errorCalls != 0 {
		t.Fatalf("expected no error logs, got %d", log.errorCalls)
	}
}

// TestDefaultRunDependencies_LoadSchemaFile_Embedded verifies default wiring uses the embedded schema without a path.
func TestDefaultRunDependencies_LoadSchemaFile_Embedded(t *testing.T) {
	deps := defaultRunDependencies()
	schema, err := deps.loadSchemaFile("")
	if err != nil {
		t.Fatalf("loadSchemaFile(embedded): %v", err)
	}
	if !strings.Contains(schema, "type") {
		t.Fatalf("embedded schema does not look like Dgraph schema: %q", schema)
	}
}

// TestRun_HelpSkipsRuntimeInitialization verifies help requests avoid config, schema, and storage boot.
func TestRun_HelpSkipsRuntimeInitialization(t *testing.T) {
	log := &stubLogger{}
	runner := &stubRunner{}
	resolveCalls := 0
	loadSchemaCalls := 0
	newStorageCalls := 0
	applyLogLevelCalls := 0
	deps := runDependencies{
		newLogger: func(io.Writer) ports.Logger { return log },
		parseGlobalArgs: func(args []string) (cli.GlobalOptions, []string, error) {
			return cli.GlobalOptions{}, args, nil
		},
		resolveConfig: func(cli.GlobalOptions) (core.Config, error) {
			resolveCalls++
			return core.Config{}, nil
		},
		applyLogLevel: func(ports.Logger, string) error {
			applyLogLevelCalls++
			return nil
		},
		loadSchemaFile: func(string) (string, error) {
			loadSchemaCalls++
			return "schema", nil
		},
		newStorage: func(string, string) (ports.StoragePort, error) {
			newStorageCalls++
			return nil, nil
		},
		newRunner: func(ports.Logger, ports.StoragePort, core.Config, string, cli.GlobalOptions) cliRunner {
			return runner
		},
		schemaPath: func() string { return "schema" },
	}
	if err := run(context.Background(), []string{"h"}, deps); err != nil {
		t.Fatalf("run help alias: %v", err)
	}
	if got, want := runner.args, []string{"help"}; len(got) != len(want) || got[0] != want[0] {
		t.Fatalf("runner args = %v, want %v", got, want)
	}
	if resolveCalls != 0 || applyLogLevelCalls != 0 || loadSchemaCalls != 0 || newStorageCalls != 0 {
		t.Fatalf("help should skip runtime init, got resolve=%d applyLogLevel=%d schema=%d storage=%d", resolveCalls, applyLogLevelCalls, loadSchemaCalls, newStorageCalls)
	}
	if log.infoCalls != 0 || log.debugCalls != 0 || log.errorCalls != 0 {
		t.Fatalf("help should not log lifecycle messages, got debug=%d info=%d error=%d", log.debugCalls, log.infoCalls, log.errorCalls)
	}

	resolveCalls = 0
	loadSchemaCalls = 0
	newStorageCalls = 0
	applyLogLevelCalls = 0
	log = &stubLogger{}
	runner = &stubRunner{}
	deps.newLogger = func(io.Writer) ports.Logger { return log }
	deps.newRunner = func(ports.Logger, ports.StoragePort, core.Config, string, cli.GlobalOptions) cliRunner {
		return runner
	}
	if err := run(context.Background(), []string{"mcp", "h"}, deps); err != nil {
		t.Fatalf("run nested help alias: %v", err)
	}
	if got, want := runner.args, []string{"help", "mcp"}; len(got) != len(want) || got[0] != want[0] || got[1] != want[1] {
		t.Fatalf("runner args = %v, want %v", got, want)
	}
	if resolveCalls != 0 || applyLogLevelCalls != 0 || loadSchemaCalls != 0 || newStorageCalls != 0 {
		t.Fatalf("nested help should skip runtime init, got resolve=%d applyLogLevel=%d schema=%d storage=%d", resolveCalls, applyLogLevelCalls, loadSchemaCalls, newStorageCalls)
	}
	if log.infoCalls != 0 || log.debugCalls != 0 || log.errorCalls != 0 {
		t.Fatalf("nested help should not log lifecycle messages, got debug=%d info=%d error=%d", log.debugCalls, log.infoCalls, log.errorCalls)
	}

	resolveCalls = 0
	loadSchemaCalls = 0
	newStorageCalls = 0
	applyLogLevelCalls = 0
	log = &stubLogger{}
	runner = &stubRunner{}
	deps.newLogger = func(io.Writer) ports.Logger { return log }
	deps.newRunner = func(ports.Logger, ports.StoragePort, core.Config, string, cli.GlobalOptions) cliRunner {
		return runner
	}
	if err := run(context.Background(), []string{"dgraph", "start", "h"}, deps); err != nil {
		t.Fatalf("run dgraph nested help alias: %v", err)
	}
	if got, want := runner.args, []string{"help", "dgraph", "start"}; len(got) != len(want) || got[0] != want[0] || got[1] != want[1] || got[2] != want[2] {
		t.Fatalf("runner args = %v, want %v", got, want)
	}
	if resolveCalls != 0 || applyLogLevelCalls != 0 || loadSchemaCalls != 0 || newStorageCalls != 0 {
		t.Fatalf("dgraph help should skip runtime init, got resolve=%d applyLogLevel=%d schema=%d storage=%d", resolveCalls, applyLogLevelCalls, loadSchemaCalls, newStorageCalls)
	}
	if log.infoCalls != 0 || log.debugCalls != 0 || log.errorCalls != 0 {
		t.Fatalf("dgraph help should not log lifecycle messages, got debug=%d info=%d error=%d", log.debugCalls, log.infoCalls, log.errorCalls)
	}
}

// TestRun_ErrorPaths verifies errors are returned when dependencies fail.
func TestRun_ErrorPaths(t *testing.T) {
	errParse := errors.New("parse")
	deps := runDependencies{
		newLogger: func(io.Writer) ports.Logger { return &stubLogger{} },
		parseGlobalArgs: func([]string) (cli.GlobalOptions, []string, error) {
			return cli.GlobalOptions{}, nil, errParse
		},
	}
	if err := run(context.Background(), nil, deps); !errors.Is(err, errParse) {
		t.Fatalf("expected parse error, got %v", err)
	}

	errResolve := errors.New("resolve")
	deps = runDependencies{
		newLogger: func(io.Writer) ports.Logger { return &stubLogger{} },
		parseGlobalArgs: func(args []string) (cli.GlobalOptions, []string, error) {
			return cli.GlobalOptions{}, args, nil
		},
		resolveConfig: func(cli.GlobalOptions) (core.Config, error) {
			return core.Config{}, errResolve
		},
	}
	if err := run(context.Background(), nil, deps); !errors.Is(err, errResolve) {
		t.Fatalf("expected resolve error, got %v", err)
	}

	errLogLevel := errors.New("loglevel")
	deps = runDependencies{
		newLogger: func(io.Writer) ports.Logger { return &stubLogger{} },
		parseGlobalArgs: func(args []string) (cli.GlobalOptions, []string, error) {
			return cli.GlobalOptions{}, args, nil
		},
		resolveConfig: func(cli.GlobalOptions) (core.Config, error) {
			return core.Config{CLI: core.CLIConfig{LogLevel: "debug"}}, nil
		},
		applyLogLevel: func(ports.Logger, string) error { return errLogLevel },
	}
	if err := run(context.Background(), nil, deps); !errors.Is(err, errLogLevel) {
		t.Fatalf("expected loglevel error, got %v", err)
	}

	errSchema := errors.New("schema")
	deps = runDependencies{
		newLogger: func(io.Writer) ports.Logger { return &stubLogger{} },
		parseGlobalArgs: func(args []string) (cli.GlobalOptions, []string, error) {
			return cli.GlobalOptions{}, args, nil
		},
		resolveConfig: func(cli.GlobalOptions) (core.Config, error) {
			return core.Config{}, nil
		},
		applyLogLevel:  func(ports.Logger, string) error { return nil },
		loadSchemaFile: func(string) (string, error) { return "", errSchema },
	}
	if err := run(context.Background(), nil, deps); !errors.Is(err, errSchema) {
		t.Fatalf("expected schema error, got %v", err)
	}

	errStorage := errors.New("storage")
	deps = runDependencies{
		newLogger: func(io.Writer) ports.Logger { return &stubLogger{} },
		parseGlobalArgs: func(args []string) (cli.GlobalOptions, []string, error) {
			return cli.GlobalOptions{}, args, nil
		},
		resolveConfig: func(cli.GlobalOptions) (core.Config, error) {
			return core.Config{}, nil
		},
		applyLogLevel:  func(ports.Logger, string) error { return nil },
		loadSchemaFile: func(string) (string, error) { return "schema", nil },
		newStorage:     func(string, string) (ports.StoragePort, error) { return nil, errStorage },
	}
	if err := run(context.Background(), nil, deps); !errors.Is(err, errStorage) {
		t.Fatalf("expected storage error, got %v", err)
	}

	errRunner := errors.New("runner")
	deps = runDependencies{
		newLogger: func(io.Writer) ports.Logger { return &stubLogger{} },
		parseGlobalArgs: func(args []string) (cli.GlobalOptions, []string, error) {
			return cli.GlobalOptions{}, args, nil
		},
		resolveConfig: func(cli.GlobalOptions) (core.Config, error) {
			return core.Config{}, nil
		},
		applyLogLevel:  func(ports.Logger, string) error { return nil },
		loadSchemaFile: func(string) (string, error) { return "schema", nil },
		newStorage:     func(string, string) (ports.StoragePort, error) { return nil, nil },
		newRunner: func(ports.Logger, ports.StoragePort, core.Config, string, cli.GlobalOptions) cliRunner {
			return &stubRunner{err: errRunner}
		},
	}
	if err := run(context.Background(), nil, deps); !errors.Is(err, errRunner) {
		t.Fatalf("expected runner error, got %v", err)
	}
}

// TestSuppressTerminalLogsForArgs verifies TUI invocations suppress stderr logging.
func TestSuppressTerminalLogsForArgs(t *testing.T) {
	cases := []struct {
		name string
		args []string
		want bool
	}{
		{name: "empty args", args: nil, want: true},
		{name: "interactive command", args: []string{"interactive"}, want: true},
		{name: "history command", args: []string{"history", "artifacts"}, want: true},
		{name: "inspect command", args: []string{"inspect"}, want: false},
		{name: "help flag", args: []string{"--help"}, want: true},
		{name: "help command", args: []string{"help"}, want: true},
		{name: "help alias", args: []string{"h"}, want: true},
		{name: "nested help alias", args: []string{"mcp", "h"}, want: true},
	}
	for _, tc := range cases {
		if got := suppressTerminalLogsForArgs(tc.args); got != tc.want {
			t.Fatalf("%s: suppressTerminalLogsForArgs(%v) = %v, want %v", tc.name, tc.args, got, tc.want)
		}
	}
}
