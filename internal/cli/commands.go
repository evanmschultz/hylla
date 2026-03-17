// Package cli wires CLI commands to application services.
package cli

import (
	"context"

	"github.com/spf13/cobra"
)

// rootCommand builds the Cobra root command for the CLI.
func (r *Runner) rootCommand(ctx context.Context) *cobra.Command {
	root := &cobra.Command{
		Use:   "hylla",
		Short: "Hylla CLI for source and artifact graph ingestion",
		Long: `Hylla ingests source snapshots into a queryable graph, then
serves that data via MCP for downstream tools and agents.

Run without arguments to launch the interactive menu.`,
		Example: `  # Inspect a local source tree
  hylla inspect --source-dir /path/to/source

  # Inspect a GitHub source at a tag
  hylla inspect --source-url https://github.com/charmbracelet/fang.git --ref v0.4.4

  # Run the MCP server
  hylla mcp --listen :7389

  # Print resolved LLM config
  hylla llm-config`,
		SilenceUsage:  true,
		SilenceErrors: true,
	}
	root.AddGroup(
		&cobra.Group{ID: "ingest", Title: "Ingest"},
		&cobra.Group{ID: "server", Title: "Server"},
		&cobra.Group{ID: "config", Title: "Config"},
	)
	registerGlobalFlags(root)
	root.AddCommand(r.inspectCommand(ctx))
	root.AddCommand(r.mcpCommand(ctx))
	root.AddCommand(r.llmConfigCommand(ctx))
	root.AddCommand(r.interactiveCommand(ctx))
	return root
}

// inspectCommand builds the inspect subcommand.
func (r *Runner) inspectCommand(ctx context.Context) *cobra.Command {
	cmd := &cobra.Command{
		Use:   "inspect",
		Short: "Ingest a source snapshot",
		Long: `Runs a structural ingest (and optional enrichment) for a source snapshot.

Advanced flags override config values and inferred defaults. See docs/README_NOTES.md for the full list and precedence order.`,
		Example: `  hylla inspect --source-dir /path/to/source
  hylla inspect --source-url https://github.com/charmbracelet/fang.git --version v0.4.4
  hylla inspect --source-url github.com/charmbracelet/fang --ref main --enrich`,
		GroupID:            "ingest",
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runInspect(ctx, args)
		},
	}
	registerInspectFlags(cmd)
	return cmd
}

// mcpCommand builds the MCP subcommand.
func (r *Runner) mcpCommand(ctx context.Context) *cobra.Command {
	cmd := &cobra.Command{
		Use:   "mcp",
		Short: "Run the MCP server",
		Long:  "Starts the MCP server for graph query and ingest tools.",
		Example: `  hylla mcp
  hylla mcp --listen :7389 --endpoint /mcp`,
		GroupID:            "server",
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runMCP(ctx, args)
		},
	}
	registerMCPFlags(cmd)
	return cmd
}

// llmConfigCommand builds the llm-config subcommand.
func (r *Runner) llmConfigCommand(ctx context.Context) *cobra.Command {
	cmd := &cobra.Command{
		Use:     "llm-config",
		Short:   "Print LLM configuration",
		Long:    "Prints the resolved LLM provider/model configuration.",
		GroupID: "config",
		RunE: func(_ *cobra.Command, _ []string) error {
			return r.runLLMConfig(ctx)
		},
	}
	return cmd
}

// interactiveCommand builds the hidden interactive subcommand.
func (r *Runner) interactiveCommand(ctx context.Context) *cobra.Command {
	cmd := &cobra.Command{
		Use:    interactiveCommandName,
		Short:  "Launch the interactive menu",
		Hidden: true,
		RunE: func(_ *cobra.Command, _ []string) error {
			return r.runInteractive(ctx)
		},
	}
	return cmd
}

// registerGlobalFlags registers persistent flags that apply to all commands.
func registerGlobalFlags(root *cobra.Command) {
	root.PersistentFlags().String("config", "", "Path to a config file")
	root.PersistentFlags().String("log-file", "", "Path to a log file (append mode)")
	root.PersistentFlags().String("log-level", "", "Log level (debug, info, warn, error)")
	root.PersistentFlags().String("dgraph-addr", "", "Dgraph gRPC address override")
	root.PersistentFlags().String("tmp-dir", "", "Temporary ingest directory override")
	root.PersistentFlags().String("mcp-discover-repo-graph", "", "Enable source graph discovery (true|false)")
	root.PersistentFlags().String("mcp-discover-local-graphs", "", "Enable local graph discovery (true|false)")
	root.PersistentFlags().StringArray("mcp-local-graph-path", nil, "Add a local graph discovery path")
}

// registerInspectFlags registers inspect-specific flags for Cobra help output.
func registerInspectFlags(cmd *cobra.Command) {
	cmd.Flags().String("source-dir", "", "Path to the source root (default: cwd)")
	cmd.Flags().String("source-url", "", "GitHub source URL to ingest (https://github.com/org/repo.git)")
	cmd.Flags().String("artifact-id", "", "Advanced: override the derived artifact ID")
	cmd.Flags().String("branch", "", "Advanced: override the branch name used in metadata")
	cmd.Flags().String("commit", "", "Advanced: override the commit hash used in metadata")
	cmd.Flags().String("ref", "", "Advanced: checkout this git ref (tag/branch/commit)")
	cmd.Flags().String("version", "", "Advanced: override recorded semver tag")
	cmd.Flags().String("run-id", "", "Advanced: override run ID (default: inspect-<timestamp>)")
	cmd.Flags().Bool("enrich", false, "Run enrichment after structural ingest (requires API keys)")
	cmd.Flags().Bool("interactive", true, "Prompt for version selection when missing (GitHub URL only)")
	cmd.Flags().String("graph", "", "Select a graph registry key to ingest into (dgraph only)")
	cmd.Flags().String("dgraph-addr", "", "Dgraph gRPC address override")
	cmd.Flags().Bool("dgraph-start", false, "Start a Dgraph Docker container before ingest")
	cmd.Flags().String("dgraph-name", "", "Dgraph Docker container name override")
	cmd.Flags().Int("dgraph-grpc-port", 0, "Dgraph gRPC host port override")
	cmd.Flags().Int("dgraph-http-port", 0, "Dgraph HTTP host port override")
	cmd.Flags().String("dgraph-image", "", "Dgraph Docker image override")
	cmd.Flags().String("dgraph-volume", "", "Dgraph Docker volume name override")
	cmd.Flags().String("summary-provider", "", "Advanced: override summary provider (registry key)")
	cmd.Flags().String("summary-model", "", "Advanced: override summary model (default: config)")
	cmd.Flags().String("embedding-model", "", "Advanced: override embedding model (default: config)")
}

// registerMCPFlags registers MCP server flags for Cobra help output.
func registerMCPFlags(cmd *cobra.Command) {
	cmd.Flags().String("transport", "streamablehttp", "MCP transport (streamablehttp)")
	cmd.Flags().String("listen", defaultMCPListenAddr, "Streamable HTTP listen address")
	cmd.Flags().String("endpoint", "/mcp", "Streamable HTTP endpoint path")
	cmd.Flags().String("default-graph", "", "Default graph registry key override")
	cmd.Flags().StringArray("graph", nil, "Graph registry key to serve (repeatable)")
	cmd.Flags().Bool("dgraph-start", false, "Start Dgraph Docker containers for graphs before serving")
	cmd.Flags().String("dgraph-name", "", "Dgraph Docker container name override (single graph)")
	cmd.Flags().Int("dgraph-grpc-port", 0, "Dgraph gRPC host port override (single graph)")
	cmd.Flags().Int("dgraph-http-port", 0, "Dgraph HTTP host port override (single graph)")
	cmd.Flags().String("dgraph-image", "", "Dgraph Docker image override")
	cmd.Flags().String("dgraph-volume", "", "Dgraph Docker volume name override")
}
