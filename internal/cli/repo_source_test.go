// Package cli provides tests for repo source helpers.
package cli

import (
	"context"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// TestParseGitHubRepoURL_HTTP verifies https parsing.
func TestParseGitHubRepoURL_HTTP(t *testing.T) {
	t.Parallel()
	repo, err := parseGitHubRepoURL("https://github.com/charmbracelet/fang.git")
	if err != nil {
		t.Fatalf("parse: %v", err)
	}
	if repo.Owner != "charmbracelet" || repo.Name != "fang" {
		t.Fatalf("unexpected repo: %+v", repo)
	}
	if repo.SourceID != "github.com/charmbracelet/fang" {
		t.Fatalf("unexpected source id: %q", repo.SourceID)
	}
}

// TestParseGitHubRepoURL_SSH verifies ssh parsing.
func TestParseGitHubRepoURL_SSH(t *testing.T) {
	t.Parallel()
	repo, err := parseGitHubRepoURL("git@github.com:charmbracelet/huh.git")
	if err != nil {
		t.Fatalf("parse: %v", err)
	}
	if repo.Owner != "charmbracelet" || repo.Name != "huh" {
		t.Fatalf("unexpected repo: %+v", repo)
	}
	if repo.CloneURL != "git@github.com:charmbracelet/huh.git" {
		t.Fatalf("unexpected clone url: %q", repo.CloneURL)
	}
}

// TestParseGitHubRepoURL_Short verifies short form parsing.
func TestParseGitHubRepoURL_Short(t *testing.T) {
	t.Parallel()
	repo, err := parseGitHubRepoURL("github.com/charmbracelet/fang")
	if err != nil {
		t.Fatalf("parse: %v", err)
	}
	if repo.CloneURL != "https://github.com/charmbracelet/fang.git" {
		t.Fatalf("unexpected clone url: %q", repo.CloneURL)
	}
}

// TestParseGitHubRepoURL_OwnerRepo verifies owner/repo shorthand parsing.
func TestParseGitHubRepoURL_OwnerRepo(t *testing.T) {
	t.Parallel()
	repo, err := parseGitHubRepoURL("charmbracelet/fang")
	if err != nil {
		t.Fatalf("parse: %v", err)
	}
	if repo.SourceID != "github.com/charmbracelet/fang" {
		t.Fatalf("unexpected source id: %q", repo.SourceID)
	}
	if repo.CloneURL != "https://github.com/charmbracelet/fang.git" {
		t.Fatalf("unexpected clone url: %q", repo.CloneURL)
	}
}

// TestParseGitHubRepoURL_OwnerRepoDotGit verifies owner/repo.git shorthand parsing.
func TestParseGitHubRepoURL_OwnerRepoDotGit(t *testing.T) {
	t.Parallel()
	repo, err := parseGitHubRepoURL("charmbracelet/fang.git")
	if err != nil {
		t.Fatalf("parse: %v", err)
	}
	if repo.SourceID != "github.com/charmbracelet/fang" {
		t.Fatalf("unexpected source id: %q", repo.SourceID)
	}
	if repo.CloneURL != "https://github.com/charmbracelet/fang.git" {
		t.Fatalf("unexpected clone url: %q", repo.CloneURL)
	}
}

// TestParseGitHubRepoURL_NonGitHub verifies unsupported URL errors.
func TestParseGitHubRepoURL_NonGitHub(t *testing.T) {
	t.Parallel()
	if _, err := parseGitHubRepoURL("https://gitlab.com/org/repo"); err == nil {
		t.Fatalf("expected error for non-github url")
	}
}

// TestParseGitHubRepoURL_InvalidPath verifies invalid GitHub paths error.
func TestParseGitHubRepoURL_InvalidPath(t *testing.T) {
	t.Parallel()
	if _, err := parseGitHubRepoURL("https://github.com/charmbracelet"); err == nil {
		t.Fatalf("expected error for incomplete repo path")
	}
	if _, err := parseGitHubRepoURL(""); err == nil {
		t.Fatalf("expected error for empty repo url")
	}
	if _, err := parseGitHubRepoURL("git@github.com:"); err == nil {
		t.Fatalf("expected error for empty ssh path")
	}
}

// TestLoadTempRepoState_Missing verifies missing state reports false.
func TestLoadTempRepoState_Missing(t *testing.T) {
	t.Parallel()
	path := filepath.Join(t.TempDir(), "state.json")
	state, ok, err := loadTempRepoState(path)
	if err != nil {
		t.Fatalf("load state: %v", err)
	}
	if ok {
		t.Fatalf("expected missing state to return ok=false")
	}
	if state.SourceURL != "" || state.SourceID != "" || state.ArtifactID != "" {
		t.Fatalf("expected empty state, got %+v", state)
	}
}

// TestTempRepoState_RoundTrip verifies write/read of temp state.
func TestTempRepoState_RoundTrip(t *testing.T) {
	t.Parallel()
	path := filepath.Join(t.TempDir(), "state.json")
	when := time.Date(2025, 2, 5, 12, 0, 0, 0, time.UTC)
	input := tempRepoState{
		SourceURL:  "https://github.com/charmbracelet/fang.git",
		SourceID:   "github.com/charmbracelet/fang",
		ArtifactID: "github.com/charmbracelet/fang",
		Ref:        "v0.4.4",
		Commit:     "abc123",
		UpdatedAt:  when,
	}
	if err := writeTempRepoState(path, input); err != nil {
		t.Fatalf("write state: %v", err)
	}
	output, ok, err := loadTempRepoState(path)
	if err != nil {
		t.Fatalf("load state: %v", err)
	}
	if !ok {
		t.Fatalf("expected state to be present")
	}
	if output.SourceURL != input.SourceURL || output.SourceID != input.SourceID || output.ArtifactID != input.ArtifactID || output.Ref != input.Ref || output.Commit != input.Commit {
		t.Fatalf("unexpected state: %+v", output)
	}
	if !output.UpdatedAt.Equal(when) {
		t.Fatalf("unexpected timestamp: %v", output.UpdatedAt)
	}
}

// TestUpdateTempRepoState verifies state updates and writes.
func TestUpdateTempRepoState(t *testing.T) {
	t.Parallel()
	tempDir := t.TempDir()
	state := tempRepoState{SourceURL: "https://github.com/charmbracelet/huh.git"}
	if err := updateTempArtifactState(tempDir, state, "github.com/charmbracelet/huh", "main", "deadbeef"); err != nil {
		t.Fatalf("update state: %v", err)
	}
	path := filepath.Join(tempDir, "state.json")
	output, ok, err := loadTempRepoState(path)
	if err != nil {
		t.Fatalf("load state: %v", err)
	}
	if !ok {
		t.Fatalf("expected state to be present")
	}
	if output.ArtifactID != "github.com/charmbracelet/huh" || output.SourceID != "" || output.Ref != "main" || output.Commit != "deadbeef" {
		t.Fatalf("unexpected state: %+v", output)
	}
}

// TestResolveRepoSource_RepoDir verifies local repo resolution.
func TestResolveRepoSource_RepoDir(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "go.mod"), []byte("module example.com/test\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source, err := resolveRepoSource(repoSourceOptions{SourceDir: root})
	if err != nil {
		t.Fatalf("resolve repo source: %v", err)
	}
	if source.RepoRoot != root {
		t.Fatalf("expected repo root %q, got %q", root, source.RepoRoot)
	}
}

// TestResolveRepoSource_RepoDirGitHubOrigin verifies local repo resolution hydrates GitHub source identity from origin.
func TestResolveRepoSource_RepoDirGitHubOrigin(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "go.mod"), []byte("module example.com/test\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if _, err := runGit(context.Background(), root, "init"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(context.Background(), root, "remote", "add", "origin", "https://github.com/charmbracelet/fang.git"); err != nil {
		t.Fatalf("git remote add origin: %v", err)
	}
	source, err := resolveRepoSource(repoSourceOptions{SourceDir: root, Ctx: context.Background()})
	if err != nil {
		t.Fatalf("resolve repo source: %v", err)
	}
	if source.RepoRoot != root {
		t.Fatalf("expected repo root %q, got %q", root, source.RepoRoot)
	}
	wantRoot, err := canonicalLocalPath(root)
	if err != nil {
		t.Fatalf("canonicalLocalPath(root): %v", err)
	}
	if source.SourceRoot != wantRoot {
		t.Fatalf("expected source root %q, got %q", wantRoot, source.SourceRoot)
	}
	if source.SourceID != "github.com/charmbracelet/fang" {
		t.Fatalf("source id = %q", source.SourceID)
	}
	if source.SourceURL != "https://github.com/charmbracelet/fang.git" {
		t.Fatalf("source url = %q", source.SourceURL)
	}
	if source.ArtifactID != "github.com/charmbracelet/fang" {
		t.Fatalf("artifact id = %q", source.ArtifactID)
	}
}

// TestResolveRepoSource_NestedModuleGitHubOriginCanonicalizesArtifactID verifies local nested modules derive source-root-relative artifact ids from the detected GitHub remote.
func TestResolveRepoSource_NestedModuleGitHubOriginCanonicalizesArtifactID(t *testing.T) {
	t.Parallel()
	ctx := context.Background()
	repo := initNestedModuleGitRepo(t)
	if _, err := runGit(ctx, repo, "remote", "add", "origin", "https://github.com/charmbracelet/fang.git"); err != nil {
		t.Fatalf("git remote add origin: %v", err)
	}
	moduleRoot := filepath.Join(repo, "codec")
	source, err := resolveRepoSource(repoSourceOptions{SourceDir: moduleRoot, Ctx: ctx})
	if err != nil {
		t.Fatalf("resolveRepoSource: %v", err)
	}
	if source.RepoRoot != moduleRoot {
		t.Fatalf("repo root = %q, want %q", source.RepoRoot, moduleRoot)
	}
	wantRoot, err := canonicalLocalPath(repo)
	if err != nil {
		t.Fatalf("canonicalLocalPath(repo): %v", err)
	}
	if source.SourceRoot != wantRoot {
		t.Fatalf("source root = %q, want %q", source.SourceRoot, wantRoot)
	}
	if source.SourceID != "github.com/charmbracelet/fang" {
		t.Fatalf("source id = %q", source.SourceID)
	}
	if source.ArtifactID != "github.com/charmbracelet/fang/codec" {
		t.Fatalf("artifact id = %q", source.ArtifactID)
	}
}

// TestResolveRepoSource_Conflicts verifies invalid option combinations error.
func TestResolveRepoSource_Conflicts(t *testing.T) {
	t.Parallel()
	_, err := resolveRepoSource(repoSourceOptions{
		SourceDir: "/tmp/repo",
		SourceURL: "https://github.com/charmbracelet/fang.git",
		RunID:     "run",
	})
	if err == nil {
		t.Fatalf("expected source_dir/source_url conflict error")
	}
	_, err = resolveRepoSource(repoSourceOptions{
		SourceURL: "https://github.com/charmbracelet/fang.git",
	})
	if err == nil {
		t.Fatalf("expected missing run_id error")
	}
}

// TestResolveRepoSource_StateMismatch verifies mismatched temp state errors.
func TestResolveRepoSource_StateMismatch(t *testing.T) {
	t.Parallel()
	tempBase := t.TempDir()
	runID := "run-123"
	tempDir := ingestTempDir(runID, tempBase)
	if err := os.MkdirAll(tempDir, 0o755); err != nil {
		t.Fatalf("mkdir temp dir: %v", err)
	}
	statePath := filepath.Join(tempDir, "state.json")
	state := tempRepoState{SourceURL: "https://github.com/example/other.git"}
	if err := writeTempRepoState(statePath, state); err != nil {
		t.Fatalf("write state: %v", err)
	}
	_, err := resolveRepoSource(repoSourceOptions{
		SourceURL: "https://github.com/charmbracelet/fang.git",
		RunID:     runID,
		TempDir:   tempBase,
	})
	if err == nil {
		t.Fatalf("expected repo url mismatch error")
	}
}

// TestCheckoutRepoRef verifies checking out a tag reference.
func TestCheckoutRepoRef(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, _ := gitRepoWithTwoCommits(t)
	if _, err := runGit(context.Background(), repo, "tag", "v0.1.0", first); err != nil {
		t.Fatalf("git tag: %v", err)
	}
	commit, err := checkoutRepoRef(repo, "v0.1.0")
	if err != nil {
		t.Fatalf("checkout ref: %v", err)
	}
	if commit != first {
		t.Fatalf("expected commit %q, got %q", first, commit)
	}
	head, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if head != first {
		t.Fatalf("expected HEAD %q, got %q", first, head)
	}
}

// TestCheckoutRepoRef_CommitHash verifies checking out a full commit hash.
func TestCheckoutRepoRef_CommitHash(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, second := gitRepoWithTwoCommits(t)
	commit, err := checkoutRepoRef(repo, second)
	if err != nil {
		t.Fatalf("checkout commit hash: %v", err)
	}
	if commit != second {
		t.Fatalf("expected commit %q, got %q", second, commit)
	}
	head, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if head != second {
		t.Fatalf("expected HEAD %q, got %q", second, head)
	}
	if first == second {
		t.Fatalf("expected distinct commit hashes, got %q", first)
	}
}

// TestCheckoutRepoRef_Empty verifies empty refs are no-ops.
func TestCheckoutRepoRef_Empty(t *testing.T) {
	t.Parallel()
	commit, err := checkoutRepoRef("ignored", "")
	if err != nil {
		t.Fatalf("expected empty ref to succeed, got %v", err)
	}
	if commit != "" {
		t.Fatalf("expected empty commit, got %q", commit)
	}
}

// TestMaterializeLocalSourceTarget_BranchUsesDetachedWorktree verifies local branch targets materialize a detached checkout when the current worktree is on another branch.
func TestMaterializeLocalSourceTarget_BranchUsesDetachedWorktree(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}

	ctx := context.Background()
	repo := initGitRepo(t)
	mainCommit, err := runGit(ctx, repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse main: %v", err)
	}
	if _, err := runGit(ctx, repo, "checkout", "-b", "fixture/branch-scope"); err != nil {
		t.Fatalf("git checkout branch: %v", err)
	}
	branchFile := filepath.Join(repo, "pkg", "beta", "branch_scope.go")
	if err := os.MkdirAll(filepath.Dir(branchFile), 0o700); err != nil {
		t.Fatalf("mkdir branch file dir: %v", err)
	}
	if err := os.WriteFile(branchFile, []byte("package beta\n\nfunc BranchScopeGreeting() string { return \"branch\" }\n"), 0o600); err != nil {
		t.Fatalf("write branch file: %v", err)
	}
	if _, err := runGit(ctx, repo, "add", "pkg/beta/branch_scope.go"); err != nil {
		t.Fatalf("git add branch file: %v", err)
	}
	if _, err := runGit(ctx, repo, "commit", "-m", "branch scope"); err != nil {
		t.Fatalf("git commit branch scope: %v", err)
	}
	branchCommit, err := runGit(ctx, repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse branch: %v", err)
	}
	if _, err := runGit(ctx, repo, "checkout", "main"); err != nil {
		t.Fatalf("git checkout main: %v", err)
	}

	source := repoSource{RepoRoot: repo}
	materialized, targetCommit, err := materializeLocalSourceTarget(ctx, source, false, "run-123", t.TempDir(), "", "fixture/branch-scope", "")
	if err != nil {
		t.Fatalf("materializeLocalSourceTarget: %v", err)
	}
	if strings.TrimSpace(targetCommit) != strings.TrimSpace(branchCommit) {
		t.Fatalf("target commit = %q, want %q", targetCommit, branchCommit)
	}
	if materialized.RepoRoot == repo {
		t.Fatalf("expected materialized repo root to differ from source repo")
	}
	head, err := runGit(ctx, materialized.RepoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse materialized head: %v", err)
	}
	if strings.TrimSpace(head) != strings.TrimSpace(branchCommit) {
		t.Fatalf("materialized head = %q, want %q", head, branchCommit)
	}
	if _, err := os.Stat(filepath.Join(materialized.RepoRoot, "pkg", "beta", "branch_scope.go")); err != nil {
		t.Fatalf("stat materialized branch file: %v", err)
	}
	if _, err := os.Stat(filepath.Join(repo, "pkg", "beta", "branch_scope.go")); !os.IsNotExist(err) {
		t.Fatalf("expected source repo on main to omit branch file, got %v", err)
	}
	if materialized.Cleanup == nil {
		t.Fatalf("expected materialized cleanup callback")
	}
	if err := materialized.Cleanup(true); err != nil {
		t.Fatalf("cleanup materialized worktree: %v", err)
	}
	if dirExists(materialized.RepoRoot) {
		t.Fatalf("expected materialized worktree to be removed")
	}
	currentHead, err := runGit(ctx, repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse source head: %v", err)
	}
	if strings.TrimSpace(currentHead) != strings.TrimSpace(mainCommit) {
		t.Fatalf("source repo head = %q, want %q", currentHead, mainCommit)
	}
}

// TestMaterializeLocalSourceTarget_RequestedRefUsesDetachedWorktree verifies local refs materialize a detached checkout at the requested revision.
func TestMaterializeLocalSourceTarget_RequestedRefUsesDetachedWorktree(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}

	ctx := context.Background()
	repo, first, second := gitRepoWithTwoCommits(t)
	if _, err := runGit(ctx, repo, "tag", "v0.1.0", first); err != nil {
		t.Fatalf("git tag: %v", err)
	}

	source := repoSource{RepoRoot: repo}
	materialized, targetCommit, err := materializeLocalSourceTarget(ctx, source, false, "run-456", t.TempDir(), "v0.1.0", "", "")
	if err != nil {
		t.Fatalf("materializeLocalSourceTarget: %v", err)
	}
	if strings.TrimSpace(targetCommit) != strings.TrimSpace(first) {
		t.Fatalf("target commit = %q, want %q", targetCommit, first)
	}
	if materialized.RepoRoot == repo {
		t.Fatalf("expected requested ref to materialize a detached worktree")
	}
	head, err := runGit(ctx, materialized.RepoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse materialized head: %v", err)
	}
	if strings.TrimSpace(head) != strings.TrimSpace(first) {
		t.Fatalf("materialized head = %q, want %q", head, first)
	}
	currentHead, err := runGit(ctx, repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse source head: %v", err)
	}
	if strings.TrimSpace(currentHead) != strings.TrimSpace(second) {
		t.Fatalf("source repo head = %q, want %q", currentHead, second)
	}
	if materialized.Cleanup == nil {
		t.Fatalf("expected materialized cleanup callback")
	}
	if err := materialized.Cleanup(true); err != nil {
		t.Fatalf("cleanup materialized worktree: %v", err)
	}
}

// TestMaterializeLocalSourceTarget_LocalGitHubOriginStillMaterializes verifies local source_dir repos with GitHub origins still use local target materialization.
func TestMaterializeLocalSourceTarget_LocalGitHubOriginStillMaterializes(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}

	ctx := context.Background()
	repo := initGitRepo(t)
	if _, err := runGit(ctx, repo, "remote", "add", "origin", "https://github.com/example/project.git"); err != nil {
		t.Fatalf("git remote add origin: %v", err)
	}
	if _, err := runGit(ctx, repo, "checkout", "-b", "feature/bootstrap"); err != nil {
		t.Fatalf("git checkout feature/bootstrap: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repo, "branch.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write branch.go: %v", err)
	}
	if _, err := runGit(ctx, repo, "add", "branch.go"); err != nil {
		t.Fatalf("git add branch.go: %v", err)
	}
	if _, err := runGit(ctx, repo, "commit", "-m", "branch"); err != nil {
		t.Fatalf("git commit branch: %v", err)
	}
	branchCommit, err := runGit(ctx, repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse branch: %v", err)
	}
	if _, err := runGit(ctx, repo, "checkout", "main"); err != nil {
		t.Fatalf("git checkout main: %v", err)
	}
	source, err := resolveRepoSource(repoSourceOptions{SourceDir: repo, Ctx: ctx})
	if err != nil {
		t.Fatalf("resolveRepoSource: %v", err)
	}
	if source.SourceURL == "" {
		t.Fatalf("expected local repo source to retain hydrated source url")
	}

	materialized, targetCommit, err := materializeLocalSourceTarget(ctx, source, false, "run-789", t.TempDir(), "", "feature/bootstrap", "")
	if err != nil {
		t.Fatalf("materializeLocalSourceTarget: %v", err)
	}
	if materialized.RepoRoot == repo {
		t.Fatalf("expected local GitHub-origin source to materialize a detached checkout")
	}
	if strings.TrimSpace(targetCommit) != strings.TrimSpace(branchCommit) {
		t.Fatalf("target commit = %q, want %q", targetCommit, branchCommit)
	}
	if materialized.Cleanup == nil {
		t.Fatalf("expected materialized cleanup callback")
	}
	if err := materialized.Cleanup(true); err != nil {
		t.Fatalf("cleanup materialized worktree: %v", err)
	}
}

// TestMaterializeLocalSourceTarget_NestedModulePreservesModulePath verifies detached local clones use the git root while restoring the nested module path.
func TestMaterializeLocalSourceTarget_NestedModulePreservesModulePath(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}

	ctx := context.Background()
	repo := initNestedModuleGitRepo(t)
	if _, err := runGit(ctx, repo, "checkout", "-b", "feature/codec-branch"); err != nil {
		t.Fatalf("git checkout feature/codec-branch: %v", err)
	}
	branchFile := filepath.Join(repo, "codec", "branch.go")
	if err := os.WriteFile(branchFile, []byte("package codec\n"), 0o600); err != nil {
		t.Fatalf("write codec/branch.go: %v", err)
	}
	if _, err := runGit(ctx, repo, "add", "codec/branch.go"); err != nil {
		t.Fatalf("git add codec/branch.go: %v", err)
	}
	if _, err := runGit(ctx, repo, "commit", "-m", "codec branch"); err != nil {
		t.Fatalf("git commit codec branch: %v", err)
	}
	branchCommit, err := runGit(ctx, repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse branch: %v", err)
	}
	if _, err := runGit(ctx, repo, "checkout", "main"); err != nil {
		t.Fatalf("git checkout main: %v", err)
	}

	nestedModuleRoot := filepath.Join(repo, "codec")
	source, err := resolveRepoSource(repoSourceOptions{SourceDir: nestedModuleRoot, Ctx: ctx})
	if err != nil {
		t.Fatalf("resolveRepoSource: %v", err)
	}
	materialized, targetCommit, err := materializeLocalSourceTarget(ctx, source, false, "run-nested", t.TempDir(), "", "feature/codec-branch", "")
	if err != nil {
		t.Fatalf("materializeLocalSourceTarget: %v", err)
	}
	if strings.TrimSpace(targetCommit) != strings.TrimSpace(branchCommit) {
		t.Fatalf("target commit = %q, want %q", targetCommit, branchCommit)
	}
	if materialized.RepoRoot == nestedModuleRoot {
		t.Fatalf("expected detached nested module path, got original path %q", materialized.RepoRoot)
	}
	if filepath.Base(materialized.RepoRoot) != "codec" {
		t.Fatalf("materialized repo root = %q, want nested codec path", materialized.RepoRoot)
	}
	if _, err := os.Stat(filepath.Join(materialized.RepoRoot, "branch.go")); err != nil {
		t.Fatalf("stat detached nested branch.go: %v", err)
	}
	head, err := runGit(ctx, materialized.RepoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse detached head: %v", err)
	}
	if strings.TrimSpace(head) != strings.TrimSpace(branchCommit) {
		t.Fatalf("detached nested head = %q, want %q", head, branchCommit)
	}
	if materialized.Cleanup == nil {
		t.Fatalf("expected nested materialized cleanup callback")
	}
	if err := materialized.Cleanup(true); err != nil {
		t.Fatalf("cleanup nested materialized worktree: %v", err)
	}
}

// TestMaterializeLocalSourceTarget_CleanupFailureStillRemoves verifies detached local clones do not leak temp dirs on failure.
func TestMaterializeLocalSourceTarget_CleanupFailureStillRemoves(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}

	ctx := context.Background()
	repo := initGitRepo(t)
	if _, err := runGit(ctx, repo, "checkout", "-b", "feature/bootstrap"); err != nil {
		t.Fatalf("git checkout feature/bootstrap: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repo, "branch.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write branch.go: %v", err)
	}
	if _, err := runGit(ctx, repo, "add", "branch.go"); err != nil {
		t.Fatalf("git add branch.go: %v", err)
	}
	if _, err := runGit(ctx, repo, "commit", "-m", "branch"); err != nil {
		t.Fatalf("git commit branch: %v", err)
	}
	if _, err := runGit(ctx, repo, "checkout", "main"); err != nil {
		t.Fatalf("git checkout main: %v", err)
	}

	source := repoSource{RepoRoot: repo}
	materialized, _, err := materializeLocalSourceTarget(ctx, source, false, "run-cleanup", t.TempDir(), "", "feature/bootstrap", "")
	if err != nil {
		t.Fatalf("materializeLocalSourceTarget: %v", err)
	}
	if materialized.Cleanup == nil {
		t.Fatalf("expected cleanup callback")
	}
	if err := materialized.Cleanup(false); err != nil {
		t.Fatalf("cleanup on failure: %v", err)
	}
	if dirExists(materialized.RepoRoot) {
		t.Fatalf("expected detached checkout to be removed on failure cleanup, got %q", materialized.RepoRoot)
	}
}

// TestIngestTempDir verifies the temp ingest path format.
func TestIngestTempDir(t *testing.T) {
	t.Parallel()
	got := ingestTempDir("run-123", filepath.Join("base", "dir"))
	want := filepath.Join("base", "dir", "ingest", "run-123")
	if got != want {
		t.Fatalf("expected %q, got %q", want, got)
	}
}

// TestDirExists verifies directory existence detection.
func TestDirExists(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	file := filepath.Join(dir, "file.txt")
	if err := os.WriteFile(file, []byte("ok"), 0o600); err != nil {
		t.Fatalf("write file: %v", err)
	}
	if !dirExists(dir) {
		t.Fatalf("expected dir to exist")
	}
	if dirExists(file) {
		t.Fatalf("expected file to not be treated as dir")
	}
	if dirExists(filepath.Join(dir, "missing")) {
		t.Fatalf("expected missing path to be false")
	}
}

// TestCloneRepoWith_UsesGitCLIWhenAvailable verifies git CLI clone selection.
func TestCloneRepoWith_UsesGitCLIWhenAvailable(t *testing.T) {
	t.Parallel()

	gitCloneCalled := false
	goGitCloneCalled := false
	err := cloneRepoWith(
		context.Background(),
		"git@github.com:acme/repo.git",
		"/tmp/repo",
		func(file string) (string, error) {
			if file != "git" {
				t.Fatalf("lookPath file = %q, want git", file)
			}
			return "/usr/bin/git", nil
		},
		func(_ context.Context, repoURL string, repoRoot string) error {
			gitCloneCalled = true
			if repoURL != "git@github.com:acme/repo.git" {
				t.Fatalf("repo url = %q, want %q", repoURL, "git@github.com:acme/repo.git")
			}
			if repoRoot != "/tmp/repo" {
				t.Fatalf("repo root = %q, want %q", repoRoot, "/tmp/repo")
			}
			return nil
		},
		func(context.Context, string, string) error {
			goGitCloneCalled = true
			return nil
		},
	)
	if err != nil {
		t.Fatalf("clone repo: %v", err)
	}
	if !gitCloneCalled {
		t.Fatalf("expected git CLI clone to run")
	}
	if goGitCloneCalled {
		t.Fatalf("expected go-git fallback to be skipped")
	}
}

// TestCloneRepoWith_UsesGoGitFallbackWhenGitMissing verifies fallback selection.
func TestCloneRepoWith_UsesGoGitFallbackWhenGitMissing(t *testing.T) {
	t.Parallel()

	gitCloneCalled := false
	goGitCloneCalled := false
	err := cloneRepoWith(
		context.Background(),
		"https://github.com/acme/repo.git",
		"/tmp/repo",
		func(string) (string, error) {
			return "", errors.New("not found")
		},
		func(context.Context, string, string) error {
			gitCloneCalled = true
			return nil
		},
		func(_ context.Context, repoURL string, repoRoot string) error {
			goGitCloneCalled = true
			if repoURL != "https://github.com/acme/repo.git" {
				t.Fatalf("repo url = %q, want %q", repoURL, "https://github.com/acme/repo.git")
			}
			if repoRoot != "/tmp/repo" {
				t.Fatalf("repo root = %q, want %q", repoRoot, "/tmp/repo")
			}
			return nil
		},
	)
	if err != nil {
		t.Fatalf("clone repo: %v", err)
	}
	if gitCloneCalled {
		t.Fatalf("expected git CLI clone to be skipped")
	}
	if !goGitCloneCalled {
		t.Fatalf("expected go-git fallback clone to run")
	}
}

// TestCloneRepoWith_GitCloneError verifies git clone errors are wrapped.
func TestCloneRepoWith_GitCloneError(t *testing.T) {
	t.Parallel()

	cloneErr := errors.New("auth failed")
	err := cloneRepoWith(
		context.Background(),
		"https://github.com/acme/repo.git",
		"/tmp/repo",
		func(string) (string, error) {
			return "/usr/bin/git", nil
		},
		func(context.Context, string, string) error {
			return cloneErr
		},
		func(context.Context, string, string) error {
			t.Fatalf("unexpected go-git fallback call")
			return nil
		},
	)
	if err == nil {
		t.Fatalf("expected clone error")
	}
	if !strings.Contains(err.Error(), "git cli clone") {
		t.Fatalf("expected git clone wrapper, got %v", err)
	}
}

// TestCloneRepoWith_ContextCancellation verifies clone cancellation returns context canceled.
func TestCloneRepoWith_ContextCancellation(t *testing.T) {
	t.Parallel()

	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	unexpectedFallbackErr := errors.New("unexpected go-git fallback call")
	started := make(chan struct{})
	errCh := make(chan error, 1)

	go func() {
		errCh <- cloneRepoWith(
			ctx,
			"https://github.com/acme/repo.git",
			"/tmp/repo",
			func(string) (string, error) {
				return "/usr/bin/git", nil
			},
			func(cloneCtx context.Context, _, _ string) error {
				close(started)
				<-cloneCtx.Done()
				return cloneCtx.Err()
			},
			func(context.Context, string, string) error {
				return unexpectedFallbackErr
			},
		)
	}()

	select {
	case <-started:
	case <-time.After(2 * time.Second):
		t.Fatalf("timed out waiting for clone start")
	}
	cancel()

	select {
	case err := <-errCh:
		if errors.Is(err, unexpectedFallbackErr) {
			t.Fatalf("go-git fallback clone should not be called")
		}
		if !errors.Is(err, context.Canceled) {
			t.Fatalf("expected context canceled error, got %v", err)
		}
	case <-time.After(2 * time.Second):
		t.Fatalf("timed out waiting for canceled clone")
	}
}

// TestIsTransientGitCloneFailure_Retryable verifies transient network/server clone failures are retryable.
func TestIsTransientGitCloneFailure_Retryable(t *testing.T) {
	t.Parallel()
	cases := []string{
		"fatal: unable to access 'https://github.com/org/repo.git/': Could not resolve host: github.com",
		"remote: Internal Server Error\nfatal: unable to access 'https://github.com/org/repo.git/': The requested URL returned error: 500",
		"fatal: unable to access 'https://github.com/org/repo.git/': TLS handshake timeout",
	}
	for _, output := range cases {
		output := output
		t.Run(output, func(t *testing.T) {
			if !isTransientGitCloneFailure(output, errors.New("exit status 128")) {
				t.Fatalf("expected transient clone failure for output %q", output)
			}
		})
	}
}

// TestIsTransientGitCloneFailure_NonRetryable verifies permanent/auth clone failures are not retried.
func TestIsTransientGitCloneFailure_NonRetryable(t *testing.T) {
	t.Parallel()
	cases := []string{
		"remote: Repository not found.",
		"fatal: Authentication failed for 'https://github.com/org/repo.git/'",
		"fatal: could not read Username for 'https://github.com': terminal prompts disabled",
	}
	for _, output := range cases {
		output := output
		t.Run(output, func(t *testing.T) {
			if isTransientGitCloneFailure(output, errors.New("exit status 128")) {
				t.Fatalf("expected non-transient clone failure for output %q", output)
			}
		})
	}
}

// TestCloneRepoWithGitCLIWith_RetriesTransientThenSucceeds verifies transient clone errors retry before succeeding.
func TestCloneRepoWithGitCLIWith_RetriesTransientThenSucceeds(t *testing.T) {
	t.Parallel()
	attempts := 0
	sleeps := 0
	err := cloneRepoWithGitCLIWith(
		context.Background(),
		"https://github.com/acme/repo.git",
		"/tmp/repo",
		func(context.Context, string, string) (string, error) {
			attempts++
			if attempts < 3 {
				return "remote: Internal Server Error\nfatal: unable to access 'https://github.com/acme/repo.git/': The requested URL returned error: 500", errors.New("exit status 128")
			}
			return "", nil
		},
		func(context.Context, time.Duration) error {
			sleeps++
			return nil
		},
	)
	if err != nil {
		t.Fatalf("cloneRepoWithGitCLIWith: %v", err)
	}
	if attempts != 3 {
		t.Fatalf("attempts = %d, want 3", attempts)
	}
	if sleeps != 2 {
		t.Fatalf("sleeps = %d, want 2", sleeps)
	}
}

// TestCloneRepoWithGitCLIWith_DoesNotRetryNonTransient verifies permanent clone errors fail fast.
func TestCloneRepoWithGitCLIWith_DoesNotRetryNonTransient(t *testing.T) {
	t.Parallel()
	attempts := 0
	sleeps := 0
	err := cloneRepoWithGitCLIWith(
		context.Background(),
		"https://github.com/acme/private-repo.git",
		"/tmp/repo",
		func(context.Context, string, string) (string, error) {
			attempts++
			return "fatal: Authentication failed for 'https://github.com/acme/private-repo.git/'", errors.New("exit status 128")
		},
		func(context.Context, time.Duration) error {
			sleeps++
			return nil
		},
	)
	if err == nil {
		t.Fatalf("expected clone error")
	}
	if attempts != 1 {
		t.Fatalf("attempts = %d, want 1", attempts)
	}
	if sleeps != 0 {
		t.Fatalf("sleeps = %d, want 0", sleeps)
	}
}

// TestCloneRepoWithGitCLIWith_TransientExhausted verifies transient failures surface retry-exhausted errors.
func TestCloneRepoWithGitCLIWith_TransientExhausted(t *testing.T) {
	t.Parallel()
	attempts := 0
	err := cloneRepoWithGitCLIWith(
		context.Background(),
		"https://github.com/acme/repo.git",
		"/tmp/repo",
		func(context.Context, string, string) (string, error) {
			attempts++
			return "fatal: unable to access 'https://github.com/acme/repo.git/': Could not resolve host: github.com", errors.New("exit status 128")
		},
		func(context.Context, time.Duration) error {
			return nil
		},
	)
	if err == nil {
		t.Fatalf("expected clone error")
	}
	if attempts != gitCloneMaxAttempts {
		t.Fatalf("attempts = %d, want %d", attempts, gitCloneMaxAttempts)
	}
	if !strings.Contains(err.Error(), "failed after 3 attempts") {
		t.Fatalf("expected retry-exhausted error, got %v", err)
	}
}
