// Package testutil provides shared helpers for integration tests.
package testutil

import (
	"bytes"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// FixtureRepoPath returns the absolute path to a cloned fixture repo or skips the test.
func FixtureRepoPath(t *testing.T, name string) string {
	t.Helper()

	root := repoRoot(t)
	path := filepath.Join(root, ".test-fixtures", name)
	info, err := os.Stat(path)
	if err != nil || !info.IsDir() {
		t.Skipf("fixture repo %q not found; run just clone-test-repos", name)
	}
	return path
}

// FixtureRevParse resolves a git ref to a commit hash for the fixture repo.
func FixtureRevParse(t *testing.T, repoPath, ref string) string {
	t.Helper()

	output, err := runGit(repoPath, "rev-parse", ref)
	if err != nil {
		t.Fatalf("git rev-parse %s: %v", ref, err)
	}
	return strings.TrimSpace(output)
}

// repoRoot walks up from the current working directory to find the repo root.
func repoRoot(t *testing.T) string {
	t.Helper()

	cwd, err := os.Getwd()
	if err != nil {
		t.Fatalf("getwd: %v", err)
	}
	path := cwd
	for {
		if fileExists(filepath.Join(path, "go.mod")) {
			return path
		}
		parent := filepath.Dir(path)
		if parent == path {
			t.Fatalf("repo root not found from %s", cwd)
		}
		path = parent
	}
}

// fileExists reports whether the file exists.
func fileExists(path string) bool {
	_, err := os.Stat(path)
	return err == nil
}

// runGit executes a git command and returns its stdout.
func runGit(repoPath string, args ...string) (string, error) {
	cmd := exec.Command("git", append([]string{"-C", repoPath}, args...)...)
	var stdout bytes.Buffer
	var stderr bytes.Buffer
	cmd.Stdout = &stdout
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		return "", fmt.Errorf("git %s: %v (%s)", strings.Join(args, " "), err, strings.TrimSpace(stderr.String()))
	}
	return stdout.String(), nil
}
