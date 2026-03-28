//go:build !race

package cli

// lockGitCommand is a no-op outside race builds.
func lockGitCommand() func() {
	return func() {}
}
