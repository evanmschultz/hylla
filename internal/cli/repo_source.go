// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"

	"github.com/go-git/go-git/v5"
	"github.com/go-git/go-git/v5/plumbing"
)

// repoSource captures the resolved repo location plus cleanup details.
type repoSource struct {
	RepoRoot string           // RepoRoot is the absolute path to the repo root.
	RepoURL  string           // RepoURL is the GitHub repo URL when cloning.
	RepoID   string           // RepoID is the inferred module path for the repo.
	Owner    string           // Owner is the GitHub repo owner when provided.
	Name     string           // Name is the GitHub repo name when provided.
	TempDir  string           // TempDir is the base temp directory for cloned repos.
	State    tempRepoState    // State tracks the repo clone metadata.
	Cleanup  func(bool) error // Cleanup removes temp data on success when non-nil.
}

// repoSourceOptions defines inputs for resolving a repo source.
type repoSourceOptions struct {
	RepoDir string          // RepoDir is a local repo path.
	RepoURL string          // RepoURL is a GitHub repo URL.
	RunID   string          // RunID scopes temp clone paths.
	TempDir string          // TempDir overrides the base temp directory.
	Ctx     context.Context // Ctx carries cancellation for clone and temp repo setup.
}

// resolveRepoSource resolves a repo source from a local path or GitHub URL.
func resolveRepoSource(options repoSourceOptions) (repoSource, error) {
	ctx := options.Ctx
	if ctx == nil {
		ctx = context.Background()
	}
	if strings.TrimSpace(options.RepoDir) != "" && strings.TrimSpace(options.RepoURL) != "" {
		return repoSource{}, fmt.Errorf("repo_dir and repo_url cannot both be set")
	}
	if strings.TrimSpace(options.RepoURL) == "" {
		repoRoot, err := resolveRepoRoot(options.RepoDir)
		if err != nil {
			return repoSource{}, err
		}
		return repoSource{RepoRoot: repoRoot}, nil
	}

	if strings.TrimSpace(options.RunID) == "" {
		return repoSource{}, fmt.Errorf("run_id is required for repo_url ingest")
	}
	repo, err := parseGitHubRepoURL(options.RepoURL)
	if err != nil {
		return repoSource{}, err
	}
	tempDir := ingestTempDir(options.RunID, options.TempDir)
	statePath := filepath.Join(tempDir, "state.json")
	repoRoot := filepath.Join(tempDir, "repo")
	state, ok, err := loadTempRepoState(statePath)
	if err != nil {
		return repoSource{}, err
	}
	if ok && state.RepoURL != repo.CloneURL {
		return repoSource{}, fmt.Errorf("existing temp repo url %q does not match requested %q", state.RepoURL, repo.CloneURL)
	}
	if !ok || !dirExists(repoRoot) {
		if err := os.MkdirAll(tempDir, 0o755); err != nil {
			return repoSource{}, fmt.Errorf("create temp repo dir: %w", err)
		}
		_ = os.RemoveAll(repoRoot)
		if err := cloneRepo(ctx, repo.CloneURL, repoRoot); err != nil {
			return repoSource{}, fmt.Errorf("clone repo: %w", err)
		}
		state = tempRepoState{RepoURL: repo.CloneURL, RepoID: repo.RepoID, UpdatedAt: time.Now().UTC()}
		if err := writeTempRepoState(statePath, state); err != nil {
			return repoSource{}, err
		}
	}
	cleanup := func(success bool) error {
		if !success {
			return nil
		}
		return os.RemoveAll(tempDir)
	}
	return repoSource{
		RepoRoot: repoRoot,
		RepoURL:  repo.CloneURL,
		RepoID:   repo.RepoID,
		Owner:    repo.Owner,
		Name:     repo.Name,
		TempDir:  tempDir,
		State:    state,
		Cleanup:  cleanup,
	}, nil
}

// ingestTempDir builds the temp directory for a run ID.
func ingestTempDir(runID string, baseDir string) string {
	baseDir = strings.TrimSpace(baseDir)
	if baseDir == "" {
		baseDir = defaultIngestTempBase()
	}
	return filepath.Join(baseDir, "ingest", runID)
}

// tempRepoState records persisted temp clone metadata.
type tempRepoState struct {
	RepoURL   string    `json:"repo_url"`
	RepoID    string    `json:"repo_id"`
	Ref       string    `json:"ref"`
	Commit    string    `json:"commit"`
	UpdatedAt time.Time `json:"updated_at"`
}

// loadTempRepoState reads the temp repo state if present.
func loadTempRepoState(path string) (tempRepoState, bool, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		if os.IsNotExist(err) {
			return tempRepoState{}, false, nil
		}
		return tempRepoState{}, false, fmt.Errorf("read temp repo state: %w", err)
	}
	var state tempRepoState
	if err := json.Unmarshal(data, &state); err != nil {
		return tempRepoState{}, false, fmt.Errorf("decode temp repo state: %w", err)
	}
	return state, true, nil
}

// writeTempRepoState persists temp repo state to disk.
func writeTempRepoState(path string, state tempRepoState) error {
	payload, err := json.Marshal(state)
	if err != nil {
		return fmt.Errorf("encode temp repo state: %w", err)
	}
	if err := os.WriteFile(path, payload, 0o600); err != nil {
		return fmt.Errorf("write temp repo state: %w", err)
	}
	return nil
}

// gitHubRepo describes a parsed GitHub repo URL.
type gitHubRepo struct {
	Owner    string // Owner is the GitHub org/user.
	Name     string // Name is the repository name.
	RepoID   string // RepoID is the module-style repo identifier.
	CloneURL string // CloneURL is the GitHub URL used for cloning.
}

// parseGitHubRepoURL validates and parses a GitHub repo URL.
func parseGitHubRepoURL(raw string) (gitHubRepo, error) {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return gitHubRepo{}, fmt.Errorf("repo_url is empty")
	}
	if strings.HasPrefix(raw, "github.com/") {
		raw = "https://" + raw
	}
	if strings.HasPrefix(raw, "git@github.com:") {
		path := strings.TrimPrefix(raw, "git@github.com:")
		return parseGitHubPath(path, true)
	}
	if strings.HasPrefix(raw, "https://github.com/") || strings.HasPrefix(raw, "http://github.com/") {
		path := strings.TrimPrefix(raw, "https://github.com/")
		path = strings.TrimPrefix(path, "http://github.com/")
		return parseGitHubPath(path, false)
	}
	return gitHubRepo{}, fmt.Errorf("non-GitHub repo URLs are not supported yet; please open an issue, discussion, or PR at github.com/evanmschultz/hylla with the URL")
}

// parseGitHubPath parses owner/repo from a GitHub URL path.
func parseGitHubPath(path string, useSSH bool) (gitHubRepo, error) {
	path = strings.TrimPrefix(path, "/")
	path = strings.TrimSuffix(path, "/")
	path = strings.TrimSuffix(path, ".git")
	parts := strings.Split(path, "/")
	if len(parts) < 2 {
		return gitHubRepo{}, fmt.Errorf("invalid GitHub repo path %q", path)
	}
	owner := strings.TrimSpace(parts[0])
	repo := strings.TrimSpace(parts[1])
	if owner == "" || repo == "" {
		return gitHubRepo{}, fmt.Errorf("invalid GitHub repo path %q", path)
	}
	repoID := fmt.Sprintf("github.com/%s/%s", owner, repo)
	cloneURL := fmt.Sprintf("https://github.com/%s/%s.git", owner, repo)
	if useSSH {
		cloneURL = fmt.Sprintf("git@github.com:%s/%s.git", owner, repo)
	}
	return gitHubRepo{Owner: owner, Name: repo, RepoID: repoID, CloneURL: cloneURL}, nil
}

// cloneRepo clones a repository URL into a local path.
//
// The system Git CLI is preferred so normal user credential helpers, SSH agent
// settings, and host-specific auth configuration are reused. If `git` is not
// installed, this falls back to go-git.
func cloneRepo(ctx context.Context, repoURL string, repoRoot string) error {
	return cloneRepoWith(ctx, repoURL, repoRoot, exec.LookPath, cloneRepoWithGitCLI, cloneRepoWithGoGit)
}

// cloneRepoWith executes clone selection with injected dependencies for tests.
func cloneRepoWith(
	ctx context.Context,
	repoURL string,
	repoRoot string,
	lookPath func(string) (string, error),
	gitClone func(context.Context, string, string) error,
	goGitClone func(context.Context, string, string) error,
) error {
	if ctx == nil {
		ctx = context.Background()
	}
	if _, err := lookPath("git"); err == nil {
		if err := gitClone(ctx, repoURL, repoRoot); err != nil {
			return fmt.Errorf("git cli clone: %w", err)
		}
		return nil
	}
	if err := goGitClone(ctx, repoURL, repoRoot); err != nil {
		return fmt.Errorf("go-git clone fallback: %w", err)
	}
	return nil
}

// cloneRepoWithGitCLI runs `git clone` for the provided repository URL.
func cloneRepoWithGitCLI(ctx context.Context, repoURL string, repoRoot string) error {
	if ctx == nil {
		ctx = context.Background()
	}
	command := exec.CommandContext(ctx, "git", "clone", repoURL, repoRoot)
	output, err := command.CombinedOutput()
	if err == nil {
		return nil
	}
	if ctxErr := ctx.Err(); ctxErr != nil {
		return ctxErr
	}
	message := strings.TrimSpace(string(output))
	if message == "" {
		return fmt.Errorf("git clone %q into %q: %w", repoURL, repoRoot, err)
	}
	return fmt.Errorf("git clone %q into %q: %w: %s", repoURL, repoRoot, err, message)
}

// cloneRepoWithGoGit clones with go-git when the Git CLI is unavailable.
func cloneRepoWithGoGit(ctx context.Context, repoURL string, repoRoot string) error {
	if ctx == nil {
		ctx = context.Background()
	}
	if _, err := git.PlainCloneContext(ctx, repoRoot, false, &git.CloneOptions{URL: repoURL}); err != nil {
		return err
	}
	return nil
}

// checkoutRepoRef checks out the requested ref in a repo and returns the commit hash.
func checkoutRepoRef(repoRoot string, ref string) (string, error) {
	ref = strings.TrimSpace(ref)
	if ref == "" {
		return "", nil
	}
	repo, err := git.PlainOpen(repoRoot)
	if err != nil {
		return "", fmt.Errorf("open repo: %w", err)
	}
	hash, err := repo.ResolveRevision(plumbing.Revision(ref))
	if err != nil {
		return "", fmt.Errorf("resolve ref %q: %w", ref, err)
	}
	worktree, err := repo.Worktree()
	if err != nil {
		return "", fmt.Errorf("open worktree: %w", err)
	}
	if err := worktree.Checkout(&git.CheckoutOptions{Hash: *hash, Force: true}); err != nil {
		return "", fmt.Errorf("checkout ref %q: %w", ref, err)
	}
	return hash.String(), nil
}
