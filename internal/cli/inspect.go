// Package cli wires CLI commands to application services.
package cli

import (
	"bufio"
	"context"
	"errors"
	"flag"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/adapters/git/gogit"
	dgraphledger "github.com/evanmschultz/hylla/internal/adapters/ledger/dgraph"
	"github.com/evanmschultz/hylla/internal/adapters/lsp/gopls"
	"github.com/evanmschultz/hylla/internal/adapters/parser/treesitter"
	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/enrichment"
	"github.com/evanmschultz/hylla/internal/ingest/structural"
	"github.com/evanmschultz/hylla/resources/prompts"
)

// inspectOptions captures configuration for the inspect command.
type inspectOptions struct {
	RepoDir         string
	RepoID          string
	Branch          string
	Commit          string
	RunID           string
	Enrich          bool
	SummaryProvider string
	SummaryModel    string
	EmbeddingModel  string
}

const (
	// openAIKeyEnv is the OpenAI API key env var.
	openAIKeyEnv = "OPENAI_API_KEY"
	// anthropicKeyEnv is the Anthropic API key env var.
	anthropicKeyEnv = "ANTHROPIC_API_KEY"
)

// runInspect performs a structural ingest for a single repo snapshot.
func (r *Runner) runInspect(ctx context.Context, args []string) error {
	options, err := parseInspectArgs(args)
	if err != nil {
		return err
	}
	config := r.config
	repoRoot, err := resolveRepoRoot(options.RepoDir)
	if err != nil {
		return err
	}
	repoID := strings.TrimSpace(options.RepoID)
	if repoID == "" {
		modulePath, err := modulePathFromGoMod(repoRoot)
		if err != nil {
			r.logger.Warn("module path unavailable; falling back to repo dir name", "err", err, "repo_root", repoRoot)
		} else {
			repoID = strings.TrimSpace(modulePath)
		}
	}
	if repoID == "" {
		repoID = filepath.Base(repoRoot)
		r.logger.Warn("repo id derived from path", "repo_id", repoID, "repo_root", repoRoot)
	}

	branch := strings.TrimSpace(options.Branch)
	commit := strings.TrimSpace(options.Commit)
	if branch == "" || commit == "" {
		foundBranch, foundCommit, err := gitMetadata(ctx, repoRoot)
		if err != nil {
			r.logger.Warn("git metadata unavailable", "err", err)
		}
		if branch == "" {
			branch = strings.TrimSpace(foundBranch)
		}
		if commit == "" {
			commit = strings.TrimSpace(foundCommit)
		}
	}
	if branch == "" {
		branch = "main"
	}
	if commit == "" {
		commit = "inspect"
	}

	runID := strings.TrimSpace(options.RunID)
	if runID == "" {
		runID = fmt.Sprintf("inspect-%s", time.Now().UTC().Format("20060102T150405Z"))
	}

	repoRef := core.RepoRef{RepoID: repoID, Branch: branch}
	metadata, _, err := r.storage.LoadRepoMetadata(ctx, repoRef)
	if err != nil {
		return err
	}
	if err := ensureCleanWorktree(ctx, repoRoot); err != nil {
		return err
	}
	latestTag, err := gitLatestTag(ctx, repoRoot)
	if err != nil {
		return err
	}
	mode := core.EnrichmentModeStructuralOnly
	if options.Enrich {
		mode = core.EnrichmentModeFull
	}
	if err := ensureCommitMonotonic(ctx, repoRoot, mode, lastCommitForMode(metadata, mode), commit); err != nil {
		return err
	}
	if err := r.storage.InstallSchema(ctx); err != nil {
		return fmt.Errorf("install schema: %w", err)
	}

	diffClient := gogit.New()
	plan, err := planStructuralIngest(ctx, repoRoot, repoRef, commit, metadata, r.storage, diffClient)
	if err != nil {
		return err
	}
	req := structural.Request{
		RepoRef: repoRef,
		RunID:   runID,
		Version: core.VersionInterval{
			Start: plan.VersionStart,
			End:   maxInt64(),
		},
		Commit: commit,
	}
	batch := core.StructuralBatch{}
	if plan.RunStructural {
		parser := treesitter.New()
		lspCtx := ctx
		if config.LSP.Timeout > 0 {
			var cancel context.CancelFunc
			lspCtx, cancel = context.WithTimeout(ctx, config.LSP.Timeout)
			defer cancel()
		}
		debugLogging := config.LSP.DebugLogging || strings.EqualFold(config.CLI.LogLevel, "debug")
		lspClient, err := gopls.New(
			lspCtx,
			repoRoot,
			gopls.WithCacheDir(config.LSP.CacheDir),
			gopls.WithLogger(r.logger),
			gopls.WithDebugLogging(debugLogging),
		)
		if err != nil {
			return err
		}
		defer func() {
			_ = lspClient.Close()
		}()
		service, err := structural.NewService(parser, lspClient, r.storage)
		if err != nil {
			return err
		}
		r.logger.Info("running inspect ingest", "repo_root", repoRoot, "repo_id", repoID, "branch", branch, "commit", commit, "run_id", runID)
		if plan.FromRev == "" {
			files, filesErr := collectGoFiles(repoRoot)
			if filesErr != nil {
				return filesErr
			}
			if len(files) == 0 {
				return fmt.Errorf("no Go files found under %s", repoRoot)
			}
			req.FilePaths = files
			req.DefinitionPaths = files
			batch, err = service.IngestWithBatch(ctx, req)
		} else {
			runner, runnerErr := structural.NewRunner(diffClient, service)
			if runnerErr != nil {
				return runnerErr
			}
			batch, err = runner.IngestRangeWithBatch(ctx, repoRoot, plan.FromRev, plan.ToRev, req)
		}
		if err != nil {
			return err
		}
	}
	if plan.Snapshot == 0 && !plan.RunStructural {
		return fmt.Errorf("no structural snapshot available for %s", repoRef.String())
	}
	if _, err := updateRepoIngestMetadata(ctx, r.storage, repoRef, repoIngestUpdate{
		Snapshot:             plan.Snapshot,
		LedgerEntry:          &core.SnapshotEntry{VersionInt: plan.Snapshot, Commit: commit},
		LastStructuralCommit: commit,
		LatestTag:            latestTag,
	}); err != nil {
		return err
	}
	if !options.Enrich {
		return nil
	}
	err = r.runInspectEnrichment(ctx, req, batch, options)
	if err != nil {
		return err
	}
	if _, err := updateRepoIngestMetadata(ctx, r.storage, repoRef, repoIngestUpdate{
		LastEnrichmentCommit: commit,
	}); err != nil {
		return err
	}
	return nil
}

// parseInspectArgs parses inspect subcommand flags.
func parseInspectArgs(args []string) (inspectOptions, error) {
	var options inspectOptions
	fs := flag.NewFlagSet("inspect", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.StringVar(&options.RepoDir, "repo-dir", "", "Path to the repository root (default: cwd)")
	fs.StringVar(&options.RepoID, "repo-id", "", "Repo ID override (default: go.mod module path)")
	fs.StringVar(&options.Branch, "branch", "", "Branch name override (default: git branch or main)")
	fs.StringVar(&options.Commit, "commit", "", "Commit hash override (default: git HEAD)")
	fs.StringVar(&options.RunID, "run-id", "", "Run ID override (default: inspect-<timestamp>)")
	fs.BoolVar(&options.Enrich, "enrich", false, "Run enrichment after structural ingest (requires API keys)")
	fs.StringVar(&options.SummaryProvider, "summary-provider", "", "Summary provider override (providers registry key)")
	fs.StringVar(&options.SummaryModel, "summary-model", "", "Summary model override (default: config)")
	fs.StringVar(&options.EmbeddingModel, "embedding-model", "", "Embedding model override (default: config)")
	if err := fs.Parse(args); err != nil {
		return inspectOptions{}, err
	}
	return options, nil
}

// resolveRepoRoot locates the module or repo root for the provided path.
func resolveRepoRoot(path string) (string, error) {
	if strings.TrimSpace(path) == "" {
		cwd, err := os.Getwd()
		if err != nil {
			return "", fmt.Errorf("get cwd: %w", err)
		}
		path = cwd
	}
	abs, err := filepath.Abs(path)
	if err != nil {
		return "", fmt.Errorf("abs repo dir: %w", err)
	}
	info, err := os.Stat(abs)
	if err != nil {
		return "", fmt.Errorf("stat repo dir: %w", err)
	}
	if !info.IsDir() {
		abs = filepath.Dir(abs)
	}
	root, err := findRepoRoot(abs)
	if err != nil {
		return "", err
	}
	if root == "" {
		return abs, nil
	}
	return root, nil
}

// findRepoRoot walks up the filesystem to find go.mod, go.work, or .git.
func findRepoRoot(path string) (string, error) {
	if strings.TrimSpace(path) == "" {
		return "", fmt.Errorf("repo root is empty")
	}
	dir := path
	for {
		if fileExists(filepath.Join(dir, "go.mod")) || fileExists(filepath.Join(dir, "go.work")) || fileExists(filepath.Join(dir, ".git")) {
			return dir, nil
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return "", fmt.Errorf("repo root not found for %s", path)
		}
		dir = parent
	}
}

// fileExists reports whether a filesystem path exists.
func fileExists(path string) bool {
	if strings.TrimSpace(path) == "" {
		return false
	}
	_, err := os.Stat(path)
	return err == nil
}

// modulePathFromGoMod extracts the module path from go.mod.
func modulePathFromGoMod(repoRoot string) (string, error) {
	goModPath := filepath.Join(repoRoot, "go.mod")
	file, err := os.Open(goModPath)
	if err != nil {
		return "", fmt.Errorf("open go.mod: %w", err)
	}
	defer func() {
		_ = file.Close()
	}()

	scanner := bufio.NewScanner(file)
	for scanner.Scan() {
		line := strings.TrimSpace(scanner.Text())
		if strings.HasPrefix(line, "module ") {
			fields := strings.Fields(line)
			if len(fields) >= 2 {
				return strings.TrimSpace(fields[1]), nil
			}
		}
	}
	if err := scanner.Err(); err != nil {
		return "", fmt.Errorf("scan go.mod: %w", err)
	}
	return "", fmt.Errorf("module path not found in %s", goModPath)
}

// gitMetadata returns the current branch name and HEAD commit hash.
func gitMetadata(ctx context.Context, repoRoot string) (string, string, error) {
	branch, err := runGit(ctx, repoRoot, "rev-parse", "--abbrev-ref", "HEAD")
	if err != nil {
		return "", "", err
	}
	commit, err := runGit(ctx, repoRoot, "rev-parse", "HEAD")
	if err != nil {
		return "", "", err
	}
	return strings.TrimSpace(branch), strings.TrimSpace(commit), nil
}

// runGit executes a git command in the target repo and returns trimmed output.
func runGit(ctx context.Context, repoRoot string, args ...string) (string, error) {
	if strings.TrimSpace(repoRoot) == "" {
		return "", fmt.Errorf("repo root is empty")
	}
	if _, err := exec.LookPath("git"); err != nil {
		return "", fmt.Errorf("git not found on PATH")
	}
	cmd := exec.CommandContext(ctx, "git", args...)
	cmd.Dir = repoRoot
	output, err := cmd.CombinedOutput()
	if err != nil {
		return "", fmt.Errorf("git %s: %w", strings.Join(args, " "), errors.New(strings.TrimSpace(string(output))))
	}
	return strings.TrimSpace(string(output)), nil
}

// collectGoFiles walks the repo and returns all Go source files.
func collectGoFiles(repoRoot string) ([]string, error) {
	if strings.TrimSpace(repoRoot) == "" {
		return nil, fmt.Errorf("repo root is empty")
	}
	var files []string
	err := filepath.WalkDir(repoRoot, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if entry.IsDir() {
			if path != repoRoot && shouldSkipDir(entry.Name()) {
				return filepath.SkipDir
			}
			return nil
		}
		if filepath.Ext(entry.Name()) != ".go" {
			return nil
		}
		files = append(files, path)
		return nil
	})
	if err != nil {
		return nil, fmt.Errorf("walk repo: %w", err)
	}
	sort.Strings(files)
	return files, nil
}

// shouldSkipDir reports whether a directory should be skipped during file discovery.
func shouldSkipDir(name string) bool {
	switch name {
	case ".git", ".hg", ".svn", "vendor", "node_modules", ".idea", ".vscode", ".test-fixtures", "testdata":
		return true
	default:
		return strings.HasPrefix(name, ".")
	}
}

// maxInt64 returns the max int64 sentinel used for open version ranges.
func maxInt64() int64 {
	return int64(^uint64(0) >> 1)
}

// runInspectEnrichment runs the enrichment pipeline after a successful inspect ingest.
func (r *Runner) runInspectEnrichment(ctx context.Context, req structural.Request, batch core.StructuralBatch, options inspectOptions) error {
	if r == nil {
		return fmt.Errorf("runner is nil")
	}
	if strings.TrimSpace(r.config.Dgraph.Addr) == "" {
		return fmt.Errorf("dgraph address is empty")
	}

	factory := newProviderFactory(r.logger, r.config)
	summaryRef, err := resolveSummaryProviderRef(options, r.config)
	if err != nil {
		return err
	}
	embeddingRef, err := resolveEmbeddingProviderRef(r.config)
	if err != nil {
		return err
	}
	summarizer, summaryMeta, err := factory.buildSummaryProvider(summaryRef)
	if err != nil {
		return err
	}
	embedder, err := factory.buildEmbeddingProvider(embeddingRef)
	if err != nil {
		return err
	}

	summaryProvider := summaryMeta.Provider
	summaryInterface := summaryMeta.Interface
	summaryModel := resolveSummaryModel(options, r.config)
	embeddingModel := resolveEmbeddingModel(options, r.config)

	ledgerClient, err := dgraphstore.Open(r.config.Dgraph.Addr)
	if err != nil {
		return fmt.Errorf("ledger client: %w", err)
	}
	defer func() {
		_ = ledgerClient.Close()
	}()
	ledger, err := dgraphledger.NewLedger(ledgerClient)
	if err != nil {
		return fmt.Errorf("ledger: %w", err)
	}
	templates, err := prompts.NewTemplateStore()
	if err != nil {
		return fmt.Errorf("template store: %w", err)
	}
	service, err := enrichment.NewService(r.storage, ledger, summarizer, embedder, templates, r.logger)
	if err != nil {
		return fmt.Errorf("enrichment service: %w", err)
	}

	blockIDs, packageIDs, projectIDs, err := resolveEnrichmentIDs(ctx, r.storage, req.RepoRef, req.Version.Start, batch)
	if err != nil {
		return err
	}
	if err := service.CreateTasks(ctx, enrichment.CreateTasksRequest{
		RepoRef:      req.RepoRef,
		RunID:        req.RunID,
		VersionStart: req.Version.Start,
		BlockIDs:     blockIDs,
		PackageIDs:   packageIDs,
		ProjectIDs:   projectIDs,
	}); err != nil {
		return fmt.Errorf("create enrichment tasks: %w", err)
	}
	r.logger.Info("running inspect enrichment", "repo_ref", req.RepoRef.String(), "run_id", req.RunID)
	return service.Run(ctx, enrichment.Request{
		RepoRef:               req.RepoRef,
		RunID:                 req.RunID,
		VersionStart:          req.Version.Start,
		SummaryProvider:       summaryProvider,
		SummaryInterface:      summaryInterface,
		SummaryVersion:        r.config.Enrichment.Version,
		SummaryModel:          summaryModel,
		SummaryMaxTokens:      r.config.Enrichment.MaxTokens,
		SummaryTemperature:    r.config.Enrichment.Temperature,
		SummaryRetryMax:       r.config.Enrichment.RetryMax,
		SummaryBudgetCalls:    r.config.Enrichment.BudgetCalls,
		EmbeddingModel:        embeddingModel,
		EmbeddingDimensions:   r.config.Embedding.Dimensions,
		EmbeddingRetryMax:     r.config.Embedding.RetryMax,
		EmbeddingBudgetCalls:  r.config.Embedding.BudgetCalls,
		EmbeddingBudgetInputs: r.config.Embedding.BudgetInputs,
		Timeout:               resolveTimeout(r.config),
	})
}

// batchIDs extracts unique node IDs from a structural batch.
func batchIDs(batch core.StructuralBatch) ([]string, []string, []string) {
	blockIDs := uniqueBlockIDs(batch.Blocks)
	packageIDs := uniquePackageIDs(batch.Packages)
	projectIDs := uniqueProjectIDs(batch.Projects)
	return blockIDs, packageIDs, projectIDs
}

// uniqueBlockIDs returns stable, de-duplicated block IDs.
func uniqueBlockIDs(blocks []core.Block) []string {
	seen := make(map[string]struct{})
	ids := make([]string, 0, len(blocks))
	for _, block := range blocks {
		id := strings.TrimSpace(block.ID)
		if id == "" {
			continue
		}
		if _, ok := seen[id]; ok {
			continue
		}
		seen[id] = struct{}{}
		ids = append(ids, id)
	}
	sort.Strings(ids)
	return ids
}

// uniquePackageIDs returns stable, de-duplicated package IDs.
func uniquePackageIDs(packages []core.Package) []string {
	seen := make(map[string]struct{})
	ids := make([]string, 0, len(packages))
	for _, pkg := range packages {
		id := strings.TrimSpace(pkg.ID)
		if id == "" {
			continue
		}
		if _, ok := seen[id]; ok {
			continue
		}
		seen[id] = struct{}{}
		ids = append(ids, id)
	}
	sort.Strings(ids)
	return ids
}

// uniqueProjectIDs returns stable, de-duplicated project IDs.
func uniqueProjectIDs(projects []core.Project) []string {
	seen := make(map[string]struct{})
	ids := make([]string, 0, len(projects))
	for _, project := range projects {
		id := strings.TrimSpace(project.ID)
		if id == "" {
			continue
		}
		if _, ok := seen[id]; ok {
			continue
		}
		seen[id] = struct{}{}
		ids = append(ids, id)
	}
	sort.Strings(ids)
	return ids
}

// resolveSummaryModel picks the summary model for inspect runs.
func resolveSummaryModel(options inspectOptions, config core.Config) string {
	if model := strings.TrimSpace(options.SummaryModel); model != "" {
		return model
	}
	if model := strings.TrimSpace(config.Enrichment.Model); model != "" {
		return model
	}
	return ""
}

// resolveEmbeddingModel picks the embedding model for inspect runs.
func resolveEmbeddingModel(options inspectOptions, config core.Config) string {
	if model := strings.TrimSpace(options.EmbeddingModel); model != "" {
		return model
	}
	if model := strings.TrimSpace(config.Embedding.Model); model != "" {
		return model
	}
	return ""
}

// resolveTimeout picks the max timeout across enrichment and embedding settings.
func resolveTimeout(config core.Config) time.Duration {
	timeout := config.Enrichment.Timeout
	if config.Embedding.Timeout > timeout {
		timeout = config.Embedding.Timeout
	}
	if timeout == 0 {
		return 60 * time.Second
	}
	return timeout
}
