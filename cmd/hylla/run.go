// Command hylla is the CLI entrypoint for the Hylla binary.
package main

import (
	"context"
	"fmt"
	"io"
	"os"
	"strings"

	"github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/cli"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// cliRunner represents the CLI execution surface needed by run.
type cliRunner interface {
	// Run executes the CLI with the provided args.
	Run(ctx context.Context, args []string) error
}

// runDependencies groups the external dependencies for run.
type runDependencies struct {
	newLogger       func(io.Writer) ports.Logger
	parseGlobalArgs func([]string) (cli.GlobalOptions, []string, error)
	resolveConfig   func(cli.GlobalOptions) (core.Config, error)
	applyLogLevel   func(ports.Logger, string) error
	loadSchemaFile  func(string) (string, error)
	newStorage      func(string, string) (ports.StoragePort, error)
	newRunner       func(ports.Logger, ports.StoragePort, core.Config, string, cli.GlobalOptions) cliRunner
	schemaPath      func() string
}

// defaultRunDependencies returns the production dependency wiring.
func defaultRunDependencies() runDependencies {
	return runDependencies{
		newLogger: func(writer io.Writer) ports.Logger {
			return logger.New(writer).With("version", version)
		},
		parseGlobalArgs: cli.ParseGlobalArgs,
		resolveConfig:   cli.ResolveConfig,
		applyLogLevel:   cli.ApplyLogLevel,
		loadSchemaFile: func(path string) (string, error) {
			path = strings.TrimSpace(path)
			if path == "" {
				schema := embeddedSchemaText()
				if schema == "" {
					return "", fmt.Errorf("embedded schema is empty")
				}
				return schema, nil
			}
			return dgraph.LoadSchemaFile(path)
		},
		newStorage: func(addr string, schema string) (ports.StoragePort, error) {
			return dgraph.NewStorage(addr, schema)
		},
		newRunner: func(log ports.Logger, storage ports.StoragePort, config core.Config, schema string, options cli.GlobalOptions) cliRunner {
			return cli.NewRunner(log, storage, config, schema, options)
		},
		schemaPath: schemaPathFromEnv,
	}
}

// withDefaults fills missing dependencies with production defaults.
func (deps runDependencies) withDefaults() runDependencies {
	defaults := defaultRunDependencies()
	if deps.newLogger == nil {
		deps.newLogger = defaults.newLogger
	}
	if deps.parseGlobalArgs == nil {
		deps.parseGlobalArgs = defaults.parseGlobalArgs
	}
	if deps.resolveConfig == nil {
		deps.resolveConfig = defaults.resolveConfig
	}
	if deps.applyLogLevel == nil {
		deps.applyLogLevel = defaults.applyLogLevel
	}
	if deps.loadSchemaFile == nil {
		deps.loadSchemaFile = defaults.loadSchemaFile
	}
	if deps.newStorage == nil {
		deps.newStorage = defaults.newStorage
	}
	if deps.newRunner == nil {
		deps.newRunner = defaults.newRunner
	}
	if deps.schemaPath == nil {
		deps.schemaPath = defaults.schemaPath
	}
	return deps
}

// run executes the CLI with injected dependencies.
func run(ctx context.Context, args []string, deps runDependencies) error {
	deps = deps.withDefaults()
	log := deps.newLogger(os.Stderr)
	options, remaining, err := deps.parseGlobalArgs(args)
	if err != nil {
		log.Error("hylla cli failed", "err", err)
		return err
	}
	remaining = cli.NormalizeHelpArgs(remaining)
	if cli.IsHelpOnlyInvocation(remaining) {
		runner := deps.newRunner(log, nil, core.DefaultConfig(), "", options)
		if err := runner.Run(ctx, remaining); err != nil {
			log.Error("hylla cli failed", "err", err)
			return err
		}
		return nil
	}
	config, err := deps.resolveConfig(options)
	if err != nil {
		log.Error("hylla config load failed", "err", err)
		return err
	}
	primaryWriter := io.Writer(os.Stderr)
	if suppressTerminalLogsForArgs(remaining) {
		primaryWriter = io.Discard
	}
	writer, closer, err := cli.CombineLogOutputs(primaryWriter, config.CLI.LogFile)
	if err != nil {
		log.Error("hylla log file init failed", "err", err, "log_file", config.CLI.LogFile)
		return err
	}
	if closer != nil {
		defer func() {
			if closeErr := closer.Close(); closeErr != nil {
				fmt.Fprintf(os.Stderr, "hylla: close log file: %v\n", closeErr)
			}
		}()
	}
	log = deps.newLogger(writer)
	log.Debug("hylla cli globals parsed", "config_path", options.ConfigPath, "log_level_flag", options.LogLevel, "log_file", config.CLI.LogFile, "remaining_args", remaining)
	if err := deps.applyLogLevel(log, config.CLI.LogLevel); err != nil {
		log.Error("hylla log level failed", "err", err)
		return err
	}
	log.Info("hylla cli starting", "dgraph_addr", config.Dgraph.Addr)
	path := deps.schemaPath()
	schema, err := deps.loadSchemaFile(path)
	if err != nil {
		log.Error("hylla schema load failed", "err", err, "schema_path", describeSchemaSource(path))
		return err
	}
	addr := strings.TrimSpace(config.Dgraph.Addr)
	if addr == "" {
		addr = "localhost:9080"
	}
	storage, err := deps.newStorage(addr, schema)
	if err != nil {
		log.Error("hylla storage init failed", "err", err)
		return err
	}
	runner := deps.newRunner(log, storage, config, schema, options)
	if err := runner.Run(ctx, remaining); err != nil {
		log.Error("hylla cli failed", "err", err)
		return err
	}
	log.Info("hylla cli completed")
	return nil
}

// describeSchemaSource renders one human-readable schema source for logs.
func describeSchemaSource(path string) string {
	path = strings.TrimSpace(path)
	if path == "" {
		return "embedded"
	}
	return path
}

// suppressTerminalLogsForArgs reports whether command output should avoid writing logger lines to stderr.
func suppressTerminalLogsForArgs(args []string) bool {
	if len(args) == 0 {
		return true
	}
	if cli.IsHelpOnlyInvocation(args) {
		return true
	}
	switch strings.TrimSpace(args[0]) {
	case "interactive", "llm-config", "history", "dgraph":
		return true
	default:
		return false
	}
}
