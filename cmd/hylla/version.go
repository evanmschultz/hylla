package main

import (
	"io"

	"github.com/evanmschultz/laslig"
	"github.com/spf13/cobra"
)

// version is the binary's reported version. It defaults to "dev" for local
// builds and is overridden at release time via -ldflags
// "-X main.version=<tag>". Kept as a package var (not a const) so the linker can
// stamp it.
var version = "dev"

// newVersionCmd builds the `hylla version` subcommand. It prints the binary
// version as a laslig key-value block to out and is the simplest exemplar of the
// "render through laslig, never fmt" rule.
func newVersionCmd(out io.Writer) *cobra.Command {
	return &cobra.Command{
		Use:   "version",
		Short: "Print the hylla binary version",
		Args:  cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			p := newPrinter(out)
			return p.KV(laslig.KV{
				Title: "hylla",
				Pairs: []laslig.Field{
					{Label: "version", Value: version, Identifier: true},
				},
			})
		},
	}
}
