package main

import (
	"io"

	"github.com/evanmschultz/laslig"
	"github.com/spf13/cobra"
)

// newPrinter constructs a laslig Printer writing to out with the auto format
// (styled on a terminal, plain otherwise). Every subcommand renders user output
// through a Printer obtained here rather than via fmt, per the project's
// human-output discipline.
func newPrinter(out io.Writer) *laslig.Printer {
	return laslig.New(out, laslig.Policy{
		Format: laslig.FormatAuto,
		Style:  laslig.StyleAuto,
	})
}

// newRootCmd assembles the `hylla` command tree: the root command plus the
// version and ingest subcommands. out is the writer subcommands render to
// (os.Stdout in production, a buffer in tests). The root itself is route-only —
// invoked bare it prints its help text, owning no behavior of its own.
func newRootCmd(out io.Writer) *cobra.Command {
	root := &cobra.Command{
		Use:   "hylla",
		Short: "Hylla structural code-graph ingest and query",
		Long: "Hylla ingests a repository's structural graph into DGraph and " +
			"serves queries over it. Run a subcommand to act; run with no " +
			"subcommand to see this help.",
		SilenceUsage:  true,
		SilenceErrors: true,
	}

	root.AddCommand(newVersionCmd(out))
	root.AddCommand(newIngestCmd(out))
	root.AddCommand(newServeCmd())
	root.AddCommand(newEditCmd(out))

	return root
}
