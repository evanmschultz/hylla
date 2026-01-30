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

	"github.com/evanmschultz/hylla/internal/adapters/enrich/anthropic"
	"github.com/evanmschultz/hylla/internal/adapters/enrich/openai"
	dgraphledger "github.com/evanmschultz/hylla/internal/adapters/ledger/dgraph"
	"github.com/evanmschultz/hylla/internal/adapters/lsp/gopls"
	"github.com/evanmschultz/hylla/internal/adapters/parser/treesitter"
	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/enrichment"
	"github.com/evanmschultz/hylla/internal/ingest/structural"
	"github.com/evanmschultz/hylla/internal/ports"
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
	// openAISummaryModelEnv overrides the OpenAI summary model.
	openAISummaryModelEnv = "HYLLA_OPENAI_SUMMARY_MODEL"
	// openAIEmbeddingModelEnv overrides the OpenAI embedding model.
	openAIEmbeddingModelEnv = "HYLLA_OPENAI_EMBED_MODEL"
	// anthropicSummaryModelEnv overrides the Anthropic summary model.
	anthropicSummaryModelEnv = "HYLLA_ANTHROPIC_SUMMARY_MODEL"
	// defaultSummaryProvider is the default summary provider for inspect enrichment.
	defaultSummaryProvider = "openai"
	// defaultOpenAISummaryModel is the lowest-cost OpenAI summary model.
	defaultOpenAISummaryModel = "gpt-4o-mini"
	// defaultOpenAIEmbeddingModel is the lowest-cost OpenAI embedding model.
	defaultOpenAIEmbeddingModel = "text-embedding-3-small"
	// defaultAnthropicSummaryModel is the lowest-cost Anthropic summary model.
	defaultAnthropicSummaryModel = "claude-3-5-haiku-latest"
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

	files, err := collectGoFiles(repoRoot)
	if err != nil {
		return err
	}
	if len(files) == 0 {
		return fmt.Errorf("no Go files found under %s", repoRoot)
	}
	if config.Ingest.MaxFiles > 0 && len(files) > config.Ingest.MaxFiles {
		files = files[:config.Ingest.MaxFiles]
		r.logger.Warn("inspect file list capped by config", "max_files", config.Ingest.MaxFiles)
	}

	parser := treesitter.New()
	lspCtx := ctx
	if config.LSP.Timeout > 0 {
		var cancel context.CancelFunc
		lspCtx, cancel = context.WithTimeout(ctx, config.LSP.Timeout)
		defer cancel()
	}
	lspClient, err := gopls.New(lspCtx, repoRoot)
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
	if err := r.storage.InstallSchema(ctx); err != nil {
		return fmt.Errorf("install schema: %w", err)
	}
	req := structural.Request{
		RepoRef:         core.RepoRef{RepoID: repoID, Branch: branch},
		RunID:           runID,
		Version:         core.VersionInterval{Start: 1, End: maxInt64()},
		Commit:          commit,
		FilePaths:       files,
		DefinitionPaths: files,
	}

	r.logger.Info("running inspect ingest", "repo_root", repoRoot, "repo_id", repoID, "branch", branch, "commit", commit, "run_id", runID)
	batch, err := service.IngestWithBatch(ctx, req)
	if err != nil {
		return err
	}
	if !options.Enrich {
		return nil
	}
	return r.runInspectEnrichment(ctx, req, batch, options)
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
	fs.StringVar(&options.SummaryProvider, "summary-provider", "", "Summary provider override (openai|anthropic)")
	fs.StringVar(&options.SummaryModel, "summary-model", "", "Summary model override (defaults to provider cheapest)")
	fs.StringVar(&options.EmbeddingModel, "embedding-model", "", "Embedding model override (default: OpenAI cheapest)")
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
	openAIKey := strings.TrimSpace(os.Getenv(openAIKeyEnv))
	if openAIKey == "" {
		return fmt.Errorf("OPENAI_API_KEY is required for inspect enrichment")
	}

	summaryProvider := strings.TrimSpace(options.SummaryProvider)
	if summaryProvider == "" {
		summaryProvider = r.config.Enrichment.Provider
	}
	summaryProvider = normalizeSummaryProvider(summaryProvider)
	if summaryProvider != "openai" && summaryProvider != "anthropic" {
		return fmt.Errorf("unsupported summary provider %q", summaryProvider)
	}
	summaryModel := resolveSummaryModel(summaryProvider, options, r.config)
	embeddingModel := resolveEmbeddingModel(options, r.config)
	summaryInterface := summaryInterfaceName(summaryProvider)
	if strings.TrimSpace(r.config.Enrichment.Interface) != "" {
		summaryInterface = strings.TrimSpace(r.config.Enrichment.Interface)
	}

	openAIClient, err := openai.NewClient(openAIKey)
	if err != nil {
		return fmt.Errorf("openai client: %w", err)
	}

	var summarizer ports.EnrichmentPort = openAIClient
	if summaryProvider == "anthropic" {
		anthropicKey := strings.TrimSpace(os.Getenv(anthropicKeyEnv))
		if anthropicKey == "" {
			return fmt.Errorf("ANTHROPIC_API_KEY is required for anthropic summaries")
		}
		anthropicClient, err := anthropic.NewClient(anthropicKey)
		if err != nil {
			return fmt.Errorf("anthropic client: %w", err)
		}
		summarizer = anthropicClient
	}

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
	service, err := enrichment.NewService(r.storage, ledger, summarizer, openAIClient, templates, r.logger)
	if err != nil {
		return fmt.Errorf("enrichment service: %w", err)
	}

	blockIDs, packageIDs, projectIDs := batchIDs(batch)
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

// normalizeSummaryProvider resolves the summary provider name.
func normalizeSummaryProvider(provider string) string {
	provider = strings.ToLower(strings.TrimSpace(provider))
	if provider == "" {
		return defaultSummaryProvider
	}
	return provider
}

// summaryInterfaceName returns the provider interface label.
func summaryInterfaceName(provider string) string {
	switch provider {
	case "anthropic":
		return "api"
	case "openai":
		return "api"
	default:
		return "api"
	}
}

// resolveSummaryModel picks the summary model for inspect runs.
func resolveSummaryModel(provider string, options inspectOptions, config core.Config) string {
	if model := strings.TrimSpace(options.SummaryModel); model != "" {
		return model
	}
	if model := strings.TrimSpace(config.Enrichment.Model); model != "" {
		if provider == "anthropic" && model == defaultOpenAISummaryModel {
			return defaultAnthropicSummaryModel
		}
		return model
	}
	if provider == "anthropic" {
		return defaultAnthropicSummaryModel
	}
	return defaultOpenAISummaryModel
}

// resolveEmbeddingModel picks the embedding model for inspect runs.
func resolveEmbeddingModel(options inspectOptions, config core.Config) string {
	if model := strings.TrimSpace(options.EmbeddingModel); model != "" {
		return model
	}
	if model := strings.TrimSpace(config.Embedding.Model); model != "" {
		return model
	}
	return defaultOpenAIEmbeddingModel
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
