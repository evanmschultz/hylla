// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"

	"github.com/go-git/go-git/v5"
	"github.com/go-git/go-git/v5/plumbing"
)

const (
	// gitCloneMaxAttempts controls transient retry attempts for git clone.
	gitCloneMaxAttempts = 3
)

// repoSource captures the resolved source location plus derived artifact details.
type repoSource struct {
	RepoRoot   string           // RepoRoot is the absolute path to the selected artifact root.
	SourceRoot string           // SourceRoot is the absolute path to the canonical source repo root.
	SourceURL  string           // SourceURL is the GitHub repo URL when cloning.
	SourceID   string           // SourceID is the stable source container identifier when known.
	ArtifactID string           // ArtifactID is the derived artifact identifier when known.
	Owner      string           // Owner is the GitHub repo owner when provided.
	Name       string           // Name is the GitHub repo name when provided.
	TempDir    string           // TempDir is the base temp directory for cloned repos.
	State      tempRepoState    // State tracks the repo clone metadata.
	Cleanup    func(bool) error // Cleanup removes temp data on success when non-nil.
}

// repoSourceOptions defines inputs for resolving a repo source.
type repoSourceOptions struct {
	SourceDir string          // SourceDir is a local repo path.
	SourceURL string          // SourceURL is a GitHub repo URL.
	RunID     string          // RunID scopes temp clone paths.
	TempDir   string          // TempDir overrides the base temp directory.
	Ctx       context.Context // Ctx carries cancellation for clone and temp repo setup.
}

// resolveRepoSource resolves a source checkout from a local path or GitHub URL.
func resolveRepoSource(options repoSourceOptions) (repoSource, error) {
	ctx := options.Ctx
	if ctx == nil {
		ctx = context.Background()
	}
	if strings.TrimSpace(options.SourceDir) != "" && strings.TrimSpace(options.SourceURL) != "" {
		return repoSource{}, fmt.Errorf("source_dir and source_url cannot both be set")
	}
	if strings.TrimSpace(options.SourceURL) == "" {
		repoRoot, err := resolveRepoRoot(options.SourceDir)
		if err != nil {
			return repoSource{}, err
		}
		source := repoSource{RepoRoot: repoRoot, SourceRoot: repoRoot}
		if gitRoot, _, err := resolveLocalCloneRoot(ctx, repoRoot); err == nil && strings.TrimSpace(gitRoot) != "" {
			source.SourceRoot = gitRoot
		}
		if repo, ok := detectGitHubRepoSource(ctx, repoRoot); ok {
			source.SourceURL = repo.CloneURL
			source.SourceID = repo.SourceID
			source.ArtifactID = canonicalArtifactIDFromSource(repoRoot, source.SourceRoot, repo.SourceID)
			source.Owner = repo.Owner
			source.Name = repo.Name
		}
		return source, nil
	}

	if strings.TrimSpace(options.RunID) == "" {
		return repoSource{}, fmt.Errorf("run_id is required for source_url ingest")
	}
	repo, err := parseGitHubRepoURL(options.SourceURL)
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
	if ok && state.SourceURL != repo.CloneURL {
		return repoSource{}, fmt.Errorf("existing temp repo url %q does not match requested %q", state.SourceURL, repo.CloneURL)
	}
	if !ok || !dirExists(repoRoot) {
		if err := os.MkdirAll(tempDir, 0o755); err != nil {
			return repoSource{}, fmt.Errorf("create temp repo dir: %w", err)
		}
		_ = os.RemoveAll(repoRoot)
		if err := cloneRepo(ctx, repo.CloneURL, repoRoot); err != nil {
			return repoSource{}, fmt.Errorf("clone repo: %w", err)
		}
		state = tempRepoState{SourceURL: repo.CloneURL, SourceID: repo.SourceID, ArtifactID: repo.SourceID, UpdatedAt: time.Now().UTC()}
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
		RepoRoot:   repoRoot,
		SourceRoot: repoRoot,
		SourceURL:  repo.CloneURL,
		SourceID:   repo.SourceID,
		ArtifactID: state.ArtifactID,
		Owner:      repo.Owner,
		Name:       repo.Name,
		TempDir:    tempDir,
		State:      state,
		Cleanup:    cleanup,
	}, nil
}

// detectGitHubRepoSource derives GitHub source metadata from a local checkout when possible.
func detectGitHubRepoSource(ctx context.Context, repoRoot string) (gitHubRepo, bool) {
	repoRoot = strings.TrimSpace(repoRoot)
	if repoRoot == "" {
		return gitHubRepo{}, false
	}
	remoteURL, err := runGit(ctx, repoRoot, "remote", "get-url", "origin")
	if err != nil {
		return gitHubRepo{}, false
	}
	repo, err := parseGitHubRepoURL(strings.TrimSpace(remoteURL))
	if err != nil {
		return gitHubRepo{}, false
	}
	return repo, true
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
	SourceURL  string    `json:"source_url"`
	SourceID   string    `json:"source_id"`
	ArtifactID string    `json:"artifact_id"`
	Ref        string    `json:"ref"`
	Commit     string    `json:"commit"`
	UpdatedAt  time.Time `json:"updated_at"`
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

// materializeLocalSourceTarget prepares a detached checkout for explicit local targets.
func materializeLocalSourceTarget(
	ctx context.Context,
	source repoSource,
	remoteSource bool,
	runID string,
	tempBase string,
	requestedRef string,
	explicitBranch string,
	explicitCommit string,
) (repoSource, string, error) {
	if remoteSource {
		return source, "", nil
	}
	repoRoot := strings.TrimSpace(source.RepoRoot)
	if repoRoot == "" {
		return source, "", fmt.Errorf("repo root is empty")
	}
	cloneRoot, repoSubpath, err := resolveLocalCloneRoot(ctx, repoRoot)
	if err != nil {
		return source, "", err
	}
	targetSelector, ok := selectLocalTargetSelector(requestedRef, explicitBranch, explicitCommit)
	if !ok {
		return source, "", nil
	}
	_, currentCommit, err := gitMetadata(ctx, cloneRoot)
	if err != nil {
		return source, "", fmt.Errorf("resolve local source git metadata: %w", err)
	}
	targetCommit, err := resolveLocalTargetCommit(ctx, cloneRoot, requestedRef, explicitBranch, explicitCommit)
	if err != nil {
		return source, "", err
	}
	if strings.EqualFold(strings.TrimSpace(currentCommit), strings.TrimSpace(targetCommit)) {
		return source, targetCommit, nil
	}
	checkoutRoot, cleanup, err := createDetachedLocalCheckout(ctx, cloneRoot, runID, tempBase, targetSelector, targetCommit)
	if err != nil {
		return source, "", err
	}
	source.SourceRoot = checkoutRoot
	source.RepoRoot = checkoutRoot
	if repoSubpath != "." {
		source.RepoRoot = filepath.Join(checkoutRoot, filepath.FromSlash(repoSubpath))
	}
	if strings.TrimSpace(source.SourceID) != "" {
		source.ArtifactID = canonicalArtifactIDFromSource(source.RepoRoot, source.SourceRoot, source.SourceID)
	}
	source.Cleanup = joinSourceCleanup(source.Cleanup, cleanup)
	return source, targetCommit, nil
}

// resolveLocalCloneRoot returns the git root used for detached local clones plus the original repo-relative subpath.
func resolveLocalCloneRoot(ctx context.Context, repoRoot string) (string, string, error) {
	repoRoot = strings.TrimSpace(repoRoot)
	if repoRoot == "" {
		return "", "", fmt.Errorf("repo root is empty")
	}
	repoRoot, err := canonicalLocalPath(repoRoot)
	if err != nil {
		return "", "", err
	}
	gitRoot, err := runGit(ctx, repoRoot, "rev-parse", "--show-toplevel")
	if err != nil {
		return repoRoot, ".", nil
	}
	gitRoot, err = canonicalLocalPath(strings.TrimSpace(gitRoot))
	if err != nil {
		return "", "", err
	}
	if gitRoot == "" {
		return repoRoot, ".", nil
	}
	rel, err := filepath.Rel(gitRoot, repoRoot)
	if err != nil {
		return "", "", fmt.Errorf("resolve repo path relative to git root: %w", err)
	}
	rel = filepath.ToSlash(filepath.Clean(strings.TrimSpace(rel)))
	if rel == "" {
		rel = "."
	}
	return gitRoot, rel, nil
}

// canonicalLocalPath returns one absolute local path with symlinks resolved when possible.
func canonicalLocalPath(path string) (string, error) {
	path = strings.TrimSpace(path)
	if path == "" {
		return "", fmt.Errorf("path is empty")
	}
	absPath, err := filepath.Abs(path)
	if err != nil {
		return "", fmt.Errorf("abs path %q: %w", path, err)
	}
	evaluated, err := filepath.EvalSymlinks(absPath)
	if err == nil && strings.TrimSpace(evaluated) != "" {
		return evaluated, nil
	}
	if !os.IsNotExist(err) {
		return "", fmt.Errorf("eval symlinks for %q: %w", absPath, err)
	}
	return absPath, nil
}

// selectLocalTargetSelector picks one explicit local target selector in priority order.
func selectLocalTargetSelector(requestedRef string, explicitBranch string, explicitCommit string) (string, bool) {
	if commit := strings.TrimSpace(explicitCommit); commit != "" {
		return commit, true
	}
	if ref := strings.TrimSpace(requestedRef); ref != "" {
		return ref, true
	}
	if branch := strings.TrimSpace(explicitBranch); branch != "" && !strings.EqualFold(branch, "HEAD") {
		return branch, true
	}
	return "", false
}

// resolveLocalTargetCommit resolves the commit hash for one explicit local target.
func resolveLocalTargetCommit(ctx context.Context, repoRoot string, requestedRef string, explicitBranch string, explicitCommit string) (string, error) {
	if commit := strings.TrimSpace(explicitCommit); commit != "" {
		return resolveCommitHash(ctx, repoRoot, commit)
	}
	if ref := strings.TrimSpace(requestedRef); ref != "" {
		return resolveCommitHash(ctx, repoRoot, ref)
	}
	if branch := strings.TrimSpace(explicitBranch); branch != "" && !strings.EqualFold(branch, "HEAD") {
		return resolveCommitHash(ctx, repoRoot, branch)
	}
	return "", nil
}

// createDetachedLocalCheckout clones one local repository checkout at the target commit.
func createDetachedLocalCheckout(ctx context.Context, repoRoot string, runID string, tempBase string, targetSelector string, targetCommit string) (string, func(bool) error, error) {
	repoRoot = strings.TrimSpace(repoRoot)
	targetCommit = strings.TrimSpace(targetCommit)
	if repoRoot == "" {
		return "", nil, fmt.Errorf("repo root is empty")
	}
	if targetCommit == "" {
		return "", nil, fmt.Errorf("target commit is empty")
	}
	baseDir := filepath.Join(ingestTempDir(runID, tempBase), "local-checkouts")
	if err := os.MkdirAll(baseDir, 0o755); err != nil {
		return "", nil, fmt.Errorf("create local checkout base dir: %w", err)
	}
	tempDir, err := os.MkdirTemp(baseDir, "checkout-")
	if err != nil {
		return "", nil, fmt.Errorf("create local checkout temp dir: %w", err)
	}
	if err := cloneLocalRepoNoCheckout(ctx, repoRoot, tempDir); err != nil {
		_ = os.RemoveAll(tempDir)
		return "", nil, fmt.Errorf("clone local source for %q: %w", strings.TrimSpace(targetSelector), err)
	}
	if _, err := checkoutRepoRef(tempDir, targetCommit); err != nil {
		_ = os.RemoveAll(tempDir)
		return "", nil, fmt.Errorf("checkout local target %q at %s: %w", strings.TrimSpace(targetSelector), targetCommit, err)
	}
	cleanup := func(bool) error { return removeDetachedLocalCheckout(tempDir) }
	return tempDir, cleanup, nil
}

// cloneLocalRepoNoCheckout clones one local repo without an initial checkout.
func cloneLocalRepoNoCheckout(ctx context.Context, repoRoot string, tempDir string) error {
	if _, err := exec.LookPath("git"); err == nil {
		if _, err := runGitCloneCommandWithArgs(ctx, "--no-checkout", repoRoot, tempDir); err != nil {
			return err
		}
		return nil
	}
	if _, err := git.PlainCloneContext(ctx, tempDir, false, &git.CloneOptions{
		URL:        repoRoot,
		NoCheckout: true,
	}); err != nil {
		return err
	}
	return nil
}

// removeDetachedLocalCheckout removes one previously materialized detached checkout.
func removeDetachedLocalCheckout(checkoutPath string) error {
	return os.RemoveAll(strings.TrimSpace(checkoutPath))
}

// joinSourceCleanup composes multiple source cleanup callbacks into one function.
func joinSourceCleanup(primary func(bool) error, secondary func(bool) error) func(bool) error {
	switch {
	case primary == nil:
		return secondary
	case secondary == nil:
		return primary
	default:
		return func(success bool) error {
			return errors.Join(secondary(success), primary(success))
		}
	}
}

// gitHubRepo describes a parsed GitHub repo URL.
type gitHubRepo struct {
	Owner    string // Owner is the GitHub org/user.
	Name     string // Name is the repository name.
	SourceID string // SourceID is the source-repo identifier.
	CloneURL string // CloneURL is the GitHub URL used for cloning.
}

// parseGitHubRepoURL validates and parses a GitHub repo URL.
func parseGitHubRepoURL(raw string) (gitHubRepo, error) {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return gitHubRepo{}, fmt.Errorf("source_url is empty")
	}
	if repo, ok := parseOwnerRepoInput(raw); ok {
		return repo, nil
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

// parseOwnerRepoInput parses owner/repo shorthand into a GitHub clone URL.
func parseOwnerRepoInput(raw string) (gitHubRepo, bool) {
	if strings.Contains(raw, "://") || strings.HasPrefix(raw, "git@") || strings.HasPrefix(raw, "github.com/") {
		return gitHubRepo{}, false
	}
	path := strings.TrimSpace(raw)
	path = strings.TrimPrefix(path, "/")
	path = strings.TrimSuffix(path, "/")
	path = strings.TrimSuffix(path, ".git")
	parts := strings.Split(path, "/")
	if len(parts) != 2 {
		return gitHubRepo{}, false
	}
	owner := strings.TrimSpace(parts[0])
	repo := strings.TrimSpace(parts[1])
	if owner == "" || repo == "" {
		return gitHubRepo{}, false
	}
	sourceID := fmt.Sprintf("github.com/%s/%s", owner, repo)
	cloneURL := fmt.Sprintf("https://github.com/%s/%s.git", owner, repo)
	return gitHubRepo{Owner: owner, Name: repo, SourceID: sourceID, CloneURL: cloneURL}, true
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
	sourceID := fmt.Sprintf("github.com/%s/%s", owner, repo)
	cloneURL := fmt.Sprintf("https://github.com/%s/%s.git", owner, repo)
	if useSSH {
		cloneURL = fmt.Sprintf("git@github.com:%s/%s.git", owner, repo)
	}
	return gitHubRepo{Owner: owner, Name: repo, SourceID: sourceID, CloneURL: cloneURL}, nil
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
	return cloneRepoWithGitCLIWith(ctx, repoURL, repoRoot, runGitCloneCommand, sleepWithContext)
}

// cloneRepoWithGitCLIWith runs `git clone` with transient retry support using injected helpers.
func cloneRepoWithGitCLIWith(
	ctx context.Context,
	repoURL string,
	repoRoot string,
	runClone func(context.Context, string, string) (string, error),
	sleep func(context.Context, time.Duration) error,
) error {
	if ctx == nil {
		ctx = context.Background()
	}
	lastOutput := ""
	var lastErr error
	for attempt := 1; attempt <= gitCloneMaxAttempts; attempt++ {
		output, err := runClone(ctx, repoURL, repoRoot)
		if err == nil {
			return nil
		}
		if ctxErr := ctx.Err(); ctxErr != nil {
			return ctxErr
		}
		lastOutput = strings.TrimSpace(output)
		lastErr = err
		if !isTransientGitCloneFailure(lastOutput, err) || attempt == gitCloneMaxAttempts {
			break
		}
		backoff := gitCloneRetryBackoff(attempt)
		if err := sleep(ctx, backoff); err != nil {
			return err
		}
	}
	if lastOutput == "" {
		if gitCloneMaxAttempts > 1 {
			return fmt.Errorf("git clone %q into %q failed after %d attempts: %w", repoURL, repoRoot, gitCloneMaxAttempts, lastErr)
		}
		return fmt.Errorf("git clone %q into %q: %w", repoURL, repoRoot, lastErr)
	}
	if gitCloneMaxAttempts > 1 {
		return fmt.Errorf("git clone %q into %q failed after %d attempts: %w: %s", repoURL, repoRoot, gitCloneMaxAttempts, lastErr, lastOutput)
	}
	return fmt.Errorf("git clone %q into %q: %w: %s", repoURL, repoRoot, lastErr, lastOutput)
}

// runGitCloneCommand executes one `git clone` command and returns trimmed output.
func runGitCloneCommand(ctx context.Context, repoURL string, repoRoot string) (string, error) {
	return runGitCloneCommandWithArgs(ctx, repoURL, repoRoot)
}

// runGitCloneCommandWithArgs executes one `git clone` command with raw args and returns trimmed output.
func runGitCloneCommandWithArgs(ctx context.Context, args ...string) (string, error) {
	command := exec.CommandContext(ctx, "git", append([]string{"clone"}, args...)...)
	output, err := command.CombinedOutput()
	return strings.TrimSpace(string(output)), err
}

// sleepWithContext blocks for a duration or returns when context is canceled.
func sleepWithContext(ctx context.Context, duration time.Duration) error {
	if duration <= 0 {
		return nil
	}
	timer := time.NewTimer(duration)
	defer timer.Stop()
	select {
	case <-ctx.Done():
		return ctx.Err()
	case <-timer.C:
		return nil
	}
}

// gitCloneRetryBackoff returns the retry delay for one clone attempt index.
func gitCloneRetryBackoff(attempt int) time.Duration {
	if attempt <= 1 {
		return time.Second
	}
	return time.Duration(attempt) * time.Second
}

// isTransientGitCloneFailure reports whether clone failure output looks temporary/retryable.
func isTransientGitCloneFailure(output string, err error) bool {
	if err == nil {
		return false
	}
	message := strings.ToLower(strings.TrimSpace(output + " " + err.Error()))
	if message == "" {
		return false
	}
	if hasAnySubstring(
		message,
		"authentication failed",
		"repository not found",
		"permission denied",
		"access denied",
		"could not read username",
		"terminal prompts disabled",
		"not authorized",
		"invalid username or password",
	) {
		return false
	}
	return hasAnySubstring(
		message,
		"could not resolve host",
		"temporary failure in name resolution",
		"requested url returned error: 500",
		"requested url returned error: 502",
		"requested url returned error: 503",
		"requested url returned error: 504",
		"internal server error",
		"service unavailable",
		"connection timed out",
		"operation timed out",
		"tls handshake timeout",
		"connection reset by peer",
		"empty reply from server",
		"remote end hung up unexpectedly",
		"network is unreachable",
		"connection refused",
		"eof",
	)
}

// hasAnySubstring reports whether message contains any candidate substring.
func hasAnySubstring(message string, candidates ...string) bool {
	for _, candidate := range candidates {
		if strings.Contains(message, candidate) {
			return true
		}
	}
	return false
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
	hash, resolvedBy, err := resolveCheckoutHash(repo, ref)
	if err != nil {
		return "", err
	}
	worktree, err := repo.Worktree()
	if err != nil {
		return "", fmt.Errorf("open worktree: %w", err)
	}
	if err := worktree.Checkout(&git.CheckoutOptions{Hash: hash, Force: true}); err != nil {
		return "", fmt.Errorf("checkout ref %q via %q: %w", ref, resolvedBy, err)
	}
	return hash.String(), nil
}

// resolveCheckoutHash resolves one checkout selector into a concrete commit hash.
func resolveCheckoutHash(repo *git.Repository, ref string) (plumbing.Hash, string, error) {
	if repo == nil {
		return plumbing.ZeroHash, "", fmt.Errorf("repo is nil")
	}
	ref = strings.TrimSpace(ref)
	if ref == "" {
		return plumbing.ZeroHash, "", fmt.Errorf("ref is empty")
	}
	if len(ref) == 40 && isLikelyGitHash(ref) {
		hash := plumbing.NewHash(ref)
		if _, err := repo.CommitObject(hash); err == nil {
			return hash, ref, nil
		}
	}
	var (
		hash    *plumbing.Hash
		lastErr error
	)
	for _, candidate := range revisionResolutionCandidates(ref) {
		resolved, err := repo.ResolveRevision(plumbing.Revision(candidate))
		if err != nil {
			lastErr = err
			continue
		}
		hash = resolved
		return *hash, candidate, nil
	}
	if lastErr != nil {
		return plumbing.ZeroHash, "", fmt.Errorf("resolve ref %q: %w", ref, lastErr)
	}
	return plumbing.ZeroHash, "", fmt.Errorf("resolve ref %q: no candidate matched", ref)
}
