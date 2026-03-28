//go:build race

package cli

import "sync"

// gitCommandMu serializes git subprocess execution in race builds.
var gitCommandMu sync.Mutex

// lockGitCommand serializes git subprocess execution when the race detector is enabled.
func lockGitCommand() func() {
	gitCommandMu.Lock()
	return gitCommandMu.Unlock
}
