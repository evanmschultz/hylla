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
  hylla llm-config

  # Manage local Dgraph instances
  hylla dgraph list`,
		SilenceUsage:  true,
		SilenceErrors: true,
	}
	root.AddGroup(
		&cobra.Group{ID: "ingest", Title: "Ingest"},
		&cobra.Group{ID: "server", Title: "Server"},
		&cobra.Group{ID: "config", Title: "Config"},
		&cobra.Group{ID: "history", Title: "History"},
		&cobra.Group{ID: "runtime", Title: "Runtime"},
	)
	registerGlobalFlags(root)
	root.AddCommand(r.inspectCommand(ctx))
	root.AddCommand(r.updateCommand(ctx))
	root.AddCommand(r.updatePolicyCommand(ctx))
	root.AddCommand(r.mcpCommand(ctx))
	root.AddCommand(r.llmConfigCommand(ctx))
	root.AddCommand(r.historyCommand(ctx))
	root.AddCommand(r.dgraphCommand(ctx))
	root.AddCommand(r.interactiveCommand(ctx))
	registerHelpCommand(root)
	return root
}

// registerHelpCommand replaces Cobra's default help command with one that also supports the short alias `h`.
func registerHelpCommand(root *cobra.Command) {
	helpCommand := &cobra.Command{
		Use:     "help [command]",
		Aliases: []string{"h"},
		Short:   "Help about any command",
		Long:    "Help provides help for any command in the application.",
		Args:    cobra.ArbitraryArgs,
		RunE: func(_ *cobra.Command, args []string) error {
			target, _, err := root.Find(args)
			if err != nil {
				return err
			}
			if target == nil {
				target = root
			}
			return target.Help()
		},
	}
	root.SetHelpCommand(helpCommand)
}

// inspectCommand builds the inspect subcommand.
func (r *Runner) inspectCommand(ctx context.Context) *cobra.Command {
	cmd := &cobra.Command{
		Use:   "inspect",
		Short: "Ingest a source snapshot",
		Long: `Runs a structural ingest plus the selected enrichment mode for a source snapshot.

Advanced flags override config values and inferred defaults. See docs/README_NOTES.md for the full list and precedence order.`,
		Example: `  hylla inspect --source-dir /path/to/source
  hylla inspect --source-url https://github.com/charmbracelet/fang.git --version v0.4.4
  hylla inspect --source-url github.com/charmbracelet/fang --ref main --enrichment-mode full_enrichment`,
		GroupID:            "ingest",
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runInspect(ctx, args)
		},
	}
	registerInspectFlags(cmd)
	return cmd
}

// updateCommand builds the update subcommand.
func (r *Runner) updateCommand(ctx context.Context) *cobra.Command {
	cmd := &cobra.Command{
		Use:   "update",
		Short: "Update already-ingested lineages",
		Long: `Resolves current targets for one or more ingested lineages according to stored
or inferred update policy, then reuses the inspect pipeline to apply any needed work.

When you also provide --source-dir, Hylla compares that local checkout HEAD against
the tracked remote target and can require an explicit local-vs-remote choice before
proceeding.`,
		Example: `  hylla update --all --dry-run
  hylla update --artifact-ref github.com/charmbracelet/fang@main --dry-run
  hylla update --artifact-ref github.com/charmbracelet/fang --branch main
  hylla update --artifact-ref github.com/evanmschultz/fantasy@feature-embeddings --source-dir /Users/evanschultz/Documents/Code/third_party/fantasy --source-choice local`,
		GroupID:            "ingest",
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runUpdate(ctx, args)
		},
	}
	registerUpdateFlags(cmd)
	return cmd
}

// updatePolicyCommand builds the update-policy parent command.
func (r *Runner) updatePolicyCommand(ctx context.Context) *cobra.Command {
	cmd := &cobra.Command{
		Use:   "update-policy",
		Short: "Inspect or set lineage update policy",
		Long: `Shows or overrides the persisted lineage update policy used by hylla update.

Use this command to inspect the current effective policy for one lineage or to pin an explicit selector for future updates.`,
		Example: `  hylla update-policy show --artifact-ref github.com/charmbracelet/fang@main
  hylla update-policy set --artifact-ref github.com/charmbracelet/fang@main --mode stable_release --selector-kind release --selector-value v0.4.4`,
		GroupID: "ingest",
	}
	showCmd := &cobra.Command{
		Use:   "show",
		Short: "Show stored or inferred policy for one lineage",
		Long: `Prints the current effective update policy for one lineage.

The reported policy can come from an explicit stored override or from the inferred default policy that hylla update would use.`,
		Example: `  hylla update-policy show --artifact-ref github.com/charmbracelet/fang@main
  hylla update-policy show --artifact-ref github.com/charmbracelet/fang --branch main --graph default`,
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runUpdatePolicyShow(ctx, args)
		},
	}
	registerUpdatePolicyShowFlags(showCmd)
	setCmd := &cobra.Command{
		Use:   "set",
		Short: "Persist explicit policy for one lineage",
		Long: `Stores an explicit update policy for one lineage so future hylla update runs use the requested mode and selector.

Use this when automatic inference is not specific enough for your release or branch-tracking workflow.`,
		Example: `  hylla update-policy set --artifact-ref github.com/charmbracelet/fang@main --mode floating_branch --tracked-branch main
  hylla update-policy set --artifact-ref github.com/charmbracelet/fang@main --mode stable_release --selector-kind release --selector-value v0.4.4`,
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runUpdatePolicySet(ctx, args)
		},
	}
	registerUpdatePolicySetFlags(setCmd)
	cmd.AddCommand(showCmd, setCmd)
	return cmd
}

// mcpCommand builds the MCP subcommand.
func (r *Runner) mcpCommand(ctx context.Context) *cobra.Command {
	cmd := &cobra.Command{
		Use:   "mcp",
		Short: "Run the MCP server",
		Long: `Starts the MCP server for graph query and ingest tools.

Use this command to serve one or more configured graphs over the selected MCP transport for downstream agents and tools.`,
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
		Use:   "llm-config",
		Short: "Print LLM configuration",
		Long: `Prints the resolved LLM provider, model, and policy configuration.

Use this command to confirm which providers and models Hylla will use after config files and environment overrides are applied.`,
		Example: `  hylla llm-config
  HYLLA_CONFIG=.hylla/config.toml hylla llm-config`,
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
	cmd.Flags().String("enrichment-mode", "", "Select structural_only|embeddings_only|full_enrichment (default: config)")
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

// registerUpdateFlags registers update-specific flags for Cobra help output.
func registerUpdateFlags(cmd *cobra.Command) {
	cmd.Flags().Bool("all", false, "Update every ingested lineage in the selected graph")
	cmd.Flags().String("artifact-ref", "", "Update one artifact lineage (artifact_id[@branch])")
	cmd.Flags().String("branch", "", "Override the artifact branch when --artifact-ref omits it")
	cmd.Flags().String("source-dir", "", "Compare one local checkout against the tracked remote target before updating")
	cmd.Flags().String("source-choice", "", "Select auto|remote|local when --source-dir is provided")
	cmd.Flags().Bool("dry-run", false, "Preview update actions without executing them")
	cmd.Flags().String("mode", "", "Filter by stable_release|floating_branch|pinned")
	cmd.Flags().String("graph", "", "Select a graph registry key to update (dgraph only)")
	cmd.Flags().String("dgraph-addr", "", "Dgraph gRPC address override")
	cmd.Flags().Bool("only-outdated", false, "Hide rows that do not require new work")
}

// registerUpdatePolicyShowFlags registers update-policy show flags for Cobra help output.
func registerUpdatePolicyShowFlags(cmd *cobra.Command) {
	cmd.Flags().String("artifact-ref", "", "Show policy for artifact_id[@branch]")
	cmd.Flags().String("branch", "", "Override the artifact branch when --artifact-ref omits it")
	cmd.Flags().String("graph", "", "Select a graph registry key (dgraph only)")
	cmd.Flags().String("dgraph-addr", "", "Dgraph gRPC address override")
}

// registerUpdatePolicySetFlags registers update-policy set flags for Cobra help output.
func registerUpdatePolicySetFlags(cmd *cobra.Command) {
	cmd.Flags().String("artifact-ref", "", "Set policy for artifact_id[@branch]")
	cmd.Flags().String("branch", "", "Override the artifact branch when --artifact-ref omits it")
	cmd.Flags().String("mode", "", "Set stable_release|floating_branch|pinned")
	cmd.Flags().String("selector-kind", "", "Set release|version_tag|prerelease_tag|branch_head|commit")
	cmd.Flags().String("selector-value", "", "Record the explicit selector payload")
	cmd.Flags().String("tracked-branch", "", "Set the tracked branch for floating updates")
	cmd.Flags().String("allow-prerelease", "", "Set true|false when prerelease tracking is allowed")
	cmd.Flags().String("graph", "", "Select a graph registry key (dgraph only)")
	cmd.Flags().String("dgraph-addr", "", "Dgraph gRPC address override")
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
