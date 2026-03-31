// Package cli provides tests for ingest repo identity helpers.
package cli

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// recordedLogEntry captures one log call for assertion checks.
type recordedLogEntry struct {
	level   string
	message string
}

// recordingLogger collects log levels/messages emitted during tests.
type recordingLogger struct {
	level   ports.LogLevel
	entries []recordedLogEntry
}

// Debug records one debug-level log call.
func (l *recordingLogger) Debug(message string, _ ...any) {
	l.entries = append(l.entries, recordedLogEntry{level: "debug", message: strings.TrimSpace(message)})
}

// Info records one info-level log call.
func (l *recordingLogger) Info(message string, _ ...any) {
	l.entries = append(l.entries, recordedLogEntry{level: "info", message: strings.TrimSpace(message)})
}

// Warn records one warn-level log call.
func (l *recordingLogger) Warn(message string, _ ...any) {
	l.entries = append(l.entries, recordedLogEntry{level: "warn", message: strings.TrimSpace(message)})
}

// Error records one error-level log call.
func (l *recordingLogger) Error(message string, _ ...any) {
	l.entries = append(l.entries, recordedLogEntry{level: "error", message: strings.TrimSpace(message)})
}

// With returns the same logger for chained logging contexts.
func (l *recordingLogger) With(_ ...any) ports.Logger { return l }

// SetLevel updates the current log level.
func (l *recordingLogger) SetLevel(level ports.LogLevel) { l.level = level }

// SetReportTimestamp is a no-op for test logger compatibility.
func (l *recordingLogger) SetReportTimestamp(_ bool) {}

// SetReportCaller is a no-op for test logger compatibility.
func (l *recordingLogger) SetReportCaller(_ bool) {}

// SetTimeFormat is a no-op for test logger compatibility.
func (l *recordingLogger) SetTimeFormat(_ string) {}

// SetPrefix is a no-op for test logger compatibility.
func (l *recordingLogger) SetPrefix(_ string) {}

// countLevel returns how many log entries were recorded for one level.
func (l *recordingLogger) countLevel(level string) int {
	level = strings.TrimSpace(strings.ToLower(level))
	count := 0
	for _, entry := range l.entries {
		if strings.ToLower(strings.TrimSpace(entry.level)) == level {
			count++
		}
	}
	return count
}

// TestResolveRepoID_PrefersCanonicalSourceID verifies GitHub-backed local ingests reuse the canonical source identity.
func TestResolveRepoID_PrefersCanonicalSourceID(t *testing.T) {
	t.Parallel()
	repo := t.TempDir()
	if err := os.WriteFile(filepath.Join(repo, "go.mod"), []byte("module example.com/module/repo\n\ngo 1.26\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	got := resolveArtifactID(repo, repo, "", "github.com/example/repo", &stubLogger{})
	if got != "github.com/example/repo" {
		t.Fatalf("resolveArtifactID() = %q, want %q", got, "github.com/example/repo")
	}
}

// TestResolveRepoID_RootlessGoWork_UsesSourceRepoIDWithoutFallbackLogs verifies canonical source ids bypass local fallback logging.
func TestResolveRepoID_RootlessGoWork_UsesSourceRepoIDWithoutFallbackLogs(t *testing.T) {
	t.Parallel()
	repo := t.TempDir()
	if err := os.WriteFile(filepath.Join(repo, "go.work"), []byte("go 1.26\n"), 0o600); err != nil {
		t.Fatalf("write go.work: %v", err)
	}
	logger := &recordingLogger{}
	got := resolveArtifactID(repo, repo, "", "github.com/example/repo", logger)
	if got != "github.com/example/repo" {
		t.Fatalf("resolveArtifactID() = %q, want %q", got, "github.com/example/repo")
	}
	if logger.countLevel("warn") != 0 {
		t.Fatalf("expected no warn-level logs for rootless go.work fallback, got %#v", logger.entries)
	}
	if logger.countLevel("info") != 0 {
		t.Fatalf("expected no info-level fallback logs when canonical source id is known, got %#v", logger.entries)
	}
}

// TestResolveRepoID_RootlessGoWork_DerivesPath_LogsInfoNotWarn verifies path-derived IDs in rootless repos are informational.
func TestResolveRepoID_RootlessGoWork_DerivesPath_LogsInfoNotWarn(t *testing.T) {
	t.Parallel()
	repo := t.TempDir()
	if err := os.WriteFile(filepath.Join(repo, "go.work"), []byte("go 1.26\n"), 0o600); err != nil {
		t.Fatalf("write go.work: %v", err)
	}
	logger := &recordingLogger{}
	got := resolveArtifactID(repo, repo, "", "", logger)
	want := filepath.Base(repo)
	if got != want {
		t.Fatalf("resolveArtifactID() = %q, want %q", got, want)
	}
	if logger.countLevel("warn") != 0 {
		t.Fatalf("expected no warn-level logs for rootless go.work fallback, got %#v", logger.entries)
	}
	if logger.countLevel("info") < 2 {
		t.Fatalf("expected two info-level fallback logs, got %#v", logger.entries)
	}
}

// TestResolveRepoID_MalformedGoMod_UsesCanonicalSourceWithoutWarn verifies malformed local go.mod files do not matter when source identity is already known.
func TestResolveRepoID_MalformedGoMod_UsesCanonicalSourceWithoutWarn(t *testing.T) {
	t.Parallel()
	repo := t.TempDir()
	if err := os.WriteFile(filepath.Join(repo, "go.mod"), []byte("go 1.26\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	logger := &recordingLogger{}
	got := resolveArtifactID(repo, repo, "", "github.com/example/repo", logger)
	if got != "github.com/example/repo" {
		t.Fatalf("resolveArtifactID() = %q, want %q", got, "github.com/example/repo")
	}
	if logger.countLevel("warn") != 0 {
		t.Fatalf("expected no warn-level fallback logs when canonical source id is known, got %#v", logger.entries)
	}
}

// TestResolveRepoID_NestedModuleUsesCanonicalSourceSubpath verifies nested local modules remain distinguishable under the canonical source identity.
func TestResolveRepoID_NestedModuleUsesCanonicalSourceSubpath(t *testing.T) {
	t.Parallel()
	repo := t.TempDir()
	moduleRoot := filepath.Join(repo, "codec")
	if err := os.MkdirAll(moduleRoot, 0o700); err != nil {
		t.Fatalf("mkdir codec: %v", err)
	}
	if err := os.WriteFile(filepath.Join(moduleRoot, "go.mod"), []byte("module example.com/module/repo/codec\n\ngo 1.26\n"), 0o600); err != nil {
		t.Fatalf("write nested go.mod: %v", err)
	}
	got := resolveArtifactID(moduleRoot, repo, "", "github.com/example/repo", &stubLogger{})
	if got != "github.com/example/repo/codec" {
		t.Fatalf("resolveArtifactID() = %q, want %q", got, "github.com/example/repo/codec")
	}
}

// TestDeriveArtifactIdentity_GitHubArtifactFallback verifies GitHub source identity falls back from explicit artifact IDs when local checkout metadata is unavailable.
func TestDeriveArtifactIdentity_GitHubArtifactFallback(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	identity := deriveArtifactIdentity(repoSource{RepoRoot: root}, "github.com/example/repo/module", root)
	if identity.SourceID != "github.com/example/repo" {
		t.Fatalf("source id = %q", identity.SourceID)
	}
	if identity.SourceURL != "https://github.com/example/repo.git" {
		t.Fatalf("source url = %q", identity.SourceURL)
	}
	if identity.SourceKind != core.SourceKindGitRepo {
		t.Fatalf("source kind = %q", identity.SourceKind)
	}
}

// TestResolveRepoBranch_DefaultBranch verifies detached heads reuse repo index default branch.
func TestResolveRepoBranch_DefaultBranch(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		loadRepoIndex:   core.ArtifactIndex{ArtifactID: "example.com/repo", DefaultBranch: "main"},
		loadRepoIndexOK: true,
	}
	got, err := resolveArtifactBranch(context.Background(), storage, "example.com/repo", "", "HEAD", &stubLogger{})
	if err != nil {
		t.Fatalf("resolveArtifactBranch: %v", err)
	}
	if got != "main" {
		t.Fatalf("resolveArtifactBranch() = %q, want %q", got, "main")
	}
}

// TestResolveRepoBranch_PrefersExplicit verifies explicit branch overrides are preserved.
func TestResolveRepoBranch_PrefersExplicit(t *testing.T) {
	t.Parallel()
	got, err := resolveArtifactBranch(context.Background(), &stubStorage{}, "example.com/repo", "release", "HEAD", &stubLogger{})
	if err != nil {
		t.Fatalf("resolveArtifactBranch: %v", err)
	}
	if got != "release" {
		t.Fatalf("resolveArtifactBranch() = %q, want %q", got, "release")
	}
}

// TestResolveCommitHash_ResolvesHead verifies empty commit-ish resolves to HEAD hash.
func TestResolveCommitHash_ResolvesHead(t *testing.T) {
	t.Parallel()
	repo := initGitRepo(t)
	want, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse HEAD: %v", err)
	}
	got, err := resolveCommitHash(context.Background(), repo, "")
	if err != nil {
		t.Fatalf("resolveCommitHash: %v", err)
	}
	if got != strings.TrimSpace(want) {
		t.Fatalf("resolveCommitHash() = %q, want %q", got, strings.TrimSpace(want))
	}
}

// TestResolveCommitHash_ResolvesSemverTag verifies semver tags resolve to their tagged commit hashes.
func TestResolveCommitHash_ResolvesSemverTag(t *testing.T) {
	t.Parallel()
	repo, first, _ := gitRepoWithTwoCommits(t)
	if _, err := runGit(context.Background(), repo, "tag", "v1.0.0", first); err != nil {
		t.Fatalf("git tag v1.0.0: %v", err)
	}
	got, err := resolveCommitHash(context.Background(), repo, "v1.0.0")
	if err != nil {
		t.Fatalf("resolveCommitHash: %v", err)
	}
	if got != strings.TrimSpace(first) {
		t.Fatalf("resolveCommitHash() = %q, want %q", got, strings.TrimSpace(first))
	}
}

// TestResolveTargetCommitHash_PrefersExplicitBranch verifies explicit branch refs win over checked-out HEAD when commit is omitted.
func TestResolveTargetCommitHash_PrefersExplicitBranch(t *testing.T) {
	t.Parallel()
	repo, mainCommit, _ := gitRepoWithTwoCommits(t)
	if _, err := runGit(context.Background(), repo, "checkout", "-b", "feature/branch-scope"); err != nil {
		t.Fatalf("git checkout feature branch: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repo, "feature.go"), []byte("package main\n\nconst featureBranch = true\n"), 0o644); err != nil {
		t.Fatalf("write feature.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "add", "feature.go"); err != nil {
		t.Fatalf("git add feature.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "commit", "-m", "feature"); err != nil {
		t.Fatalf("git commit feature: %v", err)
	}
	featureCommit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse feature: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "checkout", "main"); err != nil {
		t.Fatalf("git checkout main: %v", err)
	}
	got, err := resolveTargetCommitHash(context.Background(), repo, "", "feature/branch-scope", strings.TrimSpace(mainCommit))
	if err != nil {
		t.Fatalf("resolveTargetCommitHash: %v", err)
	}
	if got != strings.TrimSpace(featureCommit) {
		t.Fatalf("resolveTargetCommitHash() = %q, want %q", got, strings.TrimSpace(featureCommit))
	}
}

// TestResolveCommitHash_RemoteTrackingBranch verifies local resolution falls back to origin/<branch> when no local branch exists.
func TestResolveCommitHash_RemoteTrackingBranch(t *testing.T) {
	t.Parallel()

	ctx := context.Background()
	sourceRepo, _, _ := gitRepoWithTwoCommits(t)
	if _, err := runGit(ctx, sourceRepo, "checkout", "-b", "feature/branch-scope"); err != nil {
		t.Fatalf("git checkout feature branch: %v", err)
	}
	if err := os.WriteFile(filepath.Join(sourceRepo, "feature.go"), []byte("package main\n\nconst featureBranch = true\n"), 0o644); err != nil {
		t.Fatalf("write feature.go: %v", err)
	}
	if _, err := runGit(ctx, sourceRepo, "add", "feature.go"); err != nil {
		t.Fatalf("git add feature.go: %v", err)
	}
	if _, err := runGit(ctx, sourceRepo, "commit", "-m", "feature"); err != nil {
		t.Fatalf("git commit feature: %v", err)
	}
	featureCommit, err := runGit(ctx, sourceRepo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse feature: %v", err)
	}

	cloneBase := t.TempDir()
	cloneDir := filepath.Join(cloneBase, "clone")
	if _, err := runGit(ctx, cloneBase, "clone", sourceRepo, "clone"); err != nil {
		t.Fatalf("git clone: %v", err)
	}
	if _, err := runGit(ctx, cloneDir, "checkout", "main"); err != nil {
		t.Fatalf("git checkout main: %v", err)
	}
	got, err := resolveCommitHash(ctx, cloneDir, "feature/branch-scope")
	if err != nil {
		t.Fatalf("resolveCommitHash: %v", err)
	}
	if got != strings.TrimSpace(featureCommit) {
		t.Fatalf("resolveCommitHash() = %q, want %q", got, strings.TrimSpace(featureCommit))
	}
}

// TestRevisionResolutionCandidates_RemoteTrackingFallback verifies local branch resolution includes origin fallback candidates.
func TestRevisionResolutionCandidates_RemoteTrackingFallback(t *testing.T) {
	t.Parallel()

	got := revisionResolutionCandidates("feature/branch-scope")
	want := []string{
		"feature/branch-scope",
		"origin/feature/branch-scope",
		"refs/heads/feature/branch-scope",
		"refs/remotes/origin/feature/branch-scope",
	}
	if len(got) != len(want) {
		t.Fatalf("revisionResolutionCandidates len = %d, want %d (%v)", len(got), len(want), got)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("revisionResolutionCandidates[%d] = %q, want %q (%v)", i, got[i], want[i], got)
		}
	}
}
