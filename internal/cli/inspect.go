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
	"github.com/evanmschultz/hylla/internal/ingest/activation"
	"github.com/evanmschultz/hylla/internal/ingest/enrichment"
	"github.com/evanmschultz/hylla/internal/ingest/structural"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/projectpath"
	"github.com/evanmschultz/hylla/resources/prompts"
)

// inspectOptions captures configuration for the inspect command.
type inspectOptions struct {
	SourceDir                 string             // SourceDir is the local repo path.
	SourceURL                 string             // SourceURL is the GitHub repo URL to clone.
	ArtifactID                string             // ArtifactID overrides module-based detection.
	Branch                    string             // Branch overrides git branch detection.
	Commit                    string             // Commit overrides git commit detection.
	Ref                       string             // Ref selects a git ref (tag/branch/commit).
	Version                   string             // Version selects a semver tag.
	RunID                     string             // RunID overrides the inspect run ID.
	EnrichmentMode            string             // EnrichmentMode selects structural_only|embeddings_only|full_enrichment.
	Interactive               bool               // Interactive enables prompts when version is missing.
	GraphRef                  string             // GraphRef selects a named Dgraph graph for ingest.
	DgraphAddr                string             // DgraphAddr overrides the Dgraph gRPC address.
	DgraphStart               dgraphStartOptions // DgraphStart configures Docker startup overrides.
	SummaryProvider           string             // SummaryProvider overrides provider selection.
	SummaryModel              string             // SummaryModel overrides the summary model.
	EmbeddingModel            string             // EmbeddingModel overrides the embedding model.
	SuppressCompletionSummary bool               // SuppressCompletionSummary disables the final non-TUI laslig completion summary.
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
	options.RunID = externalInspectRunID(options)
	options.SuppressCompletionSummary = true
	entry := inspectRuntimeRegistryInstance{
		ID:        options.RunID,
		PID:       os.Getpid(),
		Kind:      "inspect",
		Title:     externalInspectTitleFromOptions(options),
		Status:    "running",
		RunID:     options.RunID,
		StartedAt: time.Now().UTC(),
	}
	return runWithExternalInspectRuntime(ctx, r.logger, r.config, entry, func(processLogger ports.Logger) error {
		runner := NewRunner(processLogger, r.storage, r.config, r.schema, r.options)
		return runner.runInspectWithOptions(ctx, options)
	})
}

// runInspectWithOptions performs a structural ingest using parsed options.
func (r *Runner) runInspectWithOptions(ctx context.Context, options inspectOptions) error {
	config := r.config
	target, err := resolveInspectDgraphTarget(config, options)
	if err != nil {
		return err
	}
	if options.DgraphStart.Enabled {
		instance, err := startInspectDgraph(ctx, target, options.DgraphStart)
		if err != nil {
			return err
		}
		target.Addr = instance.Addr
	}
	if err := runDgraphReachabilityCheck(ctx, target.Addr); err != nil {
		return err
	}
	storage := r.storage
	if strings.TrimSpace(target.Addr) != strings.TrimSpace(config.Dgraph.Addr) {
		storage, err = dgraphstore.NewStorage(target.Addr, r.schema)
		if err != nil {
			return err
		}
	}
	tempBase := resolveIngestTempBase(config)
	runID := strings.TrimSpace(options.RunID)
	if runID == "" {
		runID = fmt.Sprintf("inspect-%s", time.Now().UTC().Format("20060102T150405Z"))
	}
	source, err := resolveRepoSource(repoSourceOptions{
		SourceDir: options.SourceDir,
		SourceURL: options.SourceURL,
		RunID:     runID,
		TempDir:   tempBase,
		Ctx:       ctx,
	})
	if err != nil {
		return err
	}
	success := false
	defer func() {
		if source.Cleanup != nil {
			_ = source.Cleanup(success)
		}
	}()
	repoRoot := source.RepoRoot
	remoteSource := strings.TrimSpace(options.SourceURL) != ""

	requestedRef := resolveRequestedRef(options.Ref, options.Version)
	if requestedRef == "" && source.State.Ref != "" {
		requestedRef = source.State.Ref
	}
	checkoutTargetRef := resolveCheckoutTargetRef(requestedRef, options.Branch, options.Commit, source.State.Ref)

	latestRelease := ""
	if remoteSource {
		release, err := latestGitHubRelease(ctx, source.Owner, source.Name)
		if err != nil {
			r.logger.Warn("github latest release lookup failed", "err", err, "source_url", source.SourceURL)
		} else {
			latestRelease = release
		}
	}
	latestRelease, latestSemver, err := resolveSelectableLatestVersion(ctx, repoRoot, resolveSelectableArtifactID(repoRoot, options.ArtifactID, source.ArtifactID), latestRelease)
	if err != nil {
		return err
	}
	versioned := supportsVersionSelection(latestRelease, latestSemver)
	if remoteSource && strings.TrimSpace(options.Version) != "" && !versioned {
		return fmt.Errorf("version tags are not available for this repo; use --ref with a commit hash")
	}
	if remoteSource && requestedRef != "" && !versioned {
		if !isLikelyGitHash(requestedRef) {
			return fmt.Errorf("repo has no semver tags; use --ref with a commit hash")
		}
	}

	if remoteSource {
		if checkoutTargetRef == "" {
			if !versioned {
				if options.Interactive {
					selected, err := promptCommitSelection()
					if err != nil {
						return err
					}
					requestedRef = selected
				} else {
					return fmt.Errorf("repo has no semver tags; provide --ref with a commit hash")
				}
			} else if options.Interactive {
				selected, err := promptArtifactRefSelection(latestRelease, latestSemver)
				if err != nil {
					return err
				}
				requestedRef = selected
			} else {
				requestedRef = defaultArtifactRef(latestRelease, latestSemver)
			}
			checkoutTargetRef = resolveCheckoutTargetRef(requestedRef, options.Branch, options.Commit, source.State.Ref)
		} else if options.Interactive && versioned && latestRelease != "" && requestedRef != "" && latestRelease != requestedRef {
			useLatest, err := promptUseLatestRelease(latestRelease, requestedRef)
			if err != nil {
				return err
			}
			if useLatest {
				requestedRef = latestRelease
				checkoutTargetRef = resolveCheckoutTargetRef(requestedRef, options.Branch, options.Commit, source.State.Ref)
			}
		}
		if checkoutTargetRef != "" {
			checkedCommit, err := checkoutRepoRef(repoRoot, checkoutTargetRef)
			if err != nil {
				return err
			}
			if checkedCommit != "" {
				options.Commit = checkedCommit
			}
		}
	}
	localTargetCommit := ""
	source, localTargetCommit, err = materializeLocalSourceTarget(ctx, source, remoteSource, runID, tempBase, requestedRef, options.Branch, options.Commit)
	if err != nil {
		return err
	}
	if strings.TrimSpace(options.Commit) == "" && strings.TrimSpace(localTargetCommit) != "" {
		options.Commit = strings.TrimSpace(localTargetCommit)
	}
	repoRoot = source.RepoRoot
	effectiveRepoRoot, err := resolveEffectiveRepoRoot(repoRoot, requestedRef, r.logger)
	if err != nil {
		return err
	}
	disableWorkspace, err := shouldDisableWorkspaceForModuleRoot(source.RepoRoot, effectiveRepoRoot, r.logger)
	if err != nil {
		return err
	}
	repoRoot = effectiveRepoRoot
	sourceID := strings.TrimSpace(source.SourceID)
	artifactID := resolveArtifactID(repoRoot, source.SourceRoot, options.ArtifactID, sourceID, r.logger)
	identity := deriveArtifactIdentity(source, artifactID, repoRoot)
	inspectLogger := r.logger
	if inspectLogger != nil {
		fields := make([]any, 0, 6)
		if requestedRef != "" {
			fields = append(fields, "selected_ref", requestedRef)
		}
		if sourceID != "" {
			fields = append(fields, "source_id", sourceID)
		}
		if artifactID != "" {
			fields = append(fields, "artifact_id", artifactID)
		}
		if len(fields) > 0 {
			inspectLogger = inspectLogger.With(fields...)
		}
	}
	if checkoutTargetRef != "" {
		if err := updateTempArtifactState(source.TempDir, source.State, artifactID, checkoutTargetRef, options.Commit); err != nil {
			return err
		}
	}

	detectedBranch := ""
	detectedCommit := ""
	commit := strings.TrimSpace(options.Commit)
	commitExplicit := commit != ""
	if strings.TrimSpace(options.Branch) == "" || commit == "" {
		foundBranch, foundCommit, err := gitMetadata(ctx, repoRoot)
		if err != nil {
			inspectLogger.Warn("git metadata unavailable", "err", err)
		}
		if strings.TrimSpace(options.Branch) == "" {
			detectedBranch = strings.TrimSpace(foundBranch)
		}
		if commit == "" {
			detectedCommit = strings.TrimSpace(foundCommit)
		}
	}
	commit, err = resolveTargetCommitHash(ctx, repoRoot, commit, options.Branch, detectedCommit)
	if err != nil {
		return err
	}
	branch, err := resolveArtifactBranch(ctx, storage, artifactID, options.Branch, detectedBranch, inspectLogger)
	if err != nil {
		return err
	}
	tagBranch := resolveLatestTagBranch(options.Branch, detectedBranch, commitExplicit)
	latestTag, _, err := resolveModuleAwareLatestTags(ctx, source.RepoRoot, repoRoot, tagBranch)
	if err != nil {
		return err
	}

	artifactRef := core.ArtifactRef{ArtifactID: artifactID, Branch: branch}
	updatePolicy := inferUpdatePolicyForIngest(artifactRef, requestedRef, branch, commit, commitExplicit, latestRelease)
	if inspectLogger != nil {
		inspectLogger = inspectLogger.With("artifact_ref", artifactRef.String())
	}
	rollbackBootstrappedBranchOnFailure := false
	defer func() {
		if success || !rollbackBootstrappedBranchOnFailure {
			return
		}
		if err := rollbackBootstrappedBranch(ctx, storage, target.Addr, inspectLogger, artifactRef); err != nil && inspectLogger != nil {
			inspectLogger.Warn("rollback bootstrapped branch after inspect failure", "artifact_ref", artifactRef.String(), "err", err)
		}
	}()
	metadata, metadataExists, err := storage.LoadArtifactMetadata(ctx, artifactRef)
	if err != nil {
		return err
	}
	if err := ensureCleanWorktree(ctx, repoRoot); err != nil {
		return err
	}
	mode, err := resolveInspectEnrichmentMode(options.EnrichmentMode, r.config)
	if err != nil {
		return err
	}
	bootstrapResult, err := tryBootstrapBranchBaseline(ctx, repoRoot, storage, target.Addr, inspectLogger, artifactRef, commit, metadataExists)
	if err != nil {
		return err
	}
	if bootstrapResult.Applied {
		rollbackBootstrappedBranchOnFailure = true
		metadata, metadataExists, err = storage.LoadArtifactMetadata(ctx, artifactRef)
		if err != nil {
			return err
		}
		if !metadataExists {
			return fmt.Errorf("branch bootstrap did not materialize metadata for %s", artifactRef.String())
		}
		if shouldNoOpAfterBranchBootstrap(metadata, mode, commit) {
			if updatePolicy != nil {
				if _, err := updateRepoIngestMetadata(ctx, storage, artifactRef, repoIngestUpdate{UpdatePolicy: updatePolicy}); err != nil {
					return err
				}
			}
			if strings.TrimSpace(runID) != "" {
				if err := storage.ClearRunID(ctx, artifactRef, runID); err != nil {
					return err
				}
			}
			inspectLogger.Info(
				"inspect noop after branch bootstrap",
				"artifact_ref", artifactRef.String(),
				"commit", commit,
				"source", bootstrapResult.SourceRef.String(),
				"base_commit", bootstrapResult.BaseCommit,
				"exact_commit_copy", bootstrapResult.ExactCommitCopy,
			)
			if err := verifyExplicitBranchStructuralCommit(ctx, storage, artifactRef, options.Branch, commit); err != nil {
				return err
			}
			success = true
			return nil
		}
	}
	if resumeSnapshot, ok := resumeSnapshotForIncompleteFullEnrichment(metadata, mode, commit); ok {
		inspectLogger.Info(
			"resuming inspect enrichment for previously ingested commit",
			"artifact_ref", artifactRef.String(),
			"commit", commit,
			"ingest_snapshot", resumeSnapshot,
			"enrichment_status", metadata.EnrichmentStatus,
		)
		req := structural.Request{
			ArtifactRef:  artifactRef,
			SourceID:     identity.SourceID,
			SourceKind:   identity.SourceKind,
			ArtifactKind: identity.ArtifactKind,
			Language:     identity.Language,
			RootDir:      repoRoot,
			RunID:        runID,
			Version: core.VersionInterval{
				Start: 0,
				End:   maxInt64(),
			},
			Snapshot: core.VersionInterval{
				Start: resumeSnapshot,
				End:   maxInt64(),
			},
			Commit: commit,
		}
		runTotals, runCalls, err := r.runInspectEnrichment(ctx, req, core.StructuralBatch{}, options, target, storage, true, true, inspectLogger, mode)
		if err != nil {
			return err
		}
		if err := maybeRenderInspectCompletionSummary(options, artifactRef, runID, mode, resumeSnapshot, commit, runTotals, runCalls); err != nil {
			return err
		}
		if _, err := updateRepoIngestMetadata(ctx, storage, artifactRef, repoIngestUpdate{
			SourceID:             identity.SourceID,
			SourceKind:           identity.SourceKind,
			SourceURL:            identity.SourceURL,
			ArtifactKind:         identity.ArtifactKind,
			ArtifactSubpath:      identity.ArtifactSubpath,
			Language:             identity.Language,
			UpdatePolicy:         updatePolicy,
			LastEnrichmentCommit: commit,
		}); err != nil {
			return err
		}
		success = true
		return nil
	}
	if refreshSnapshot, ok := duplicateCommitRefreshSnapshot(metadata, mode, commit); ok {
		versionInfo, err := buildRepoVersionInfo(ctx, repoRoot, artifactID, commit, latestTag, latestRelease)
		if err != nil {
			return err
		}
		refreshUpdate := repoIngestUpdate{
			SourceID:        identity.SourceID,
			SourceKind:      identity.SourceKind,
			SourceURL:       identity.SourceURL,
			ArtifactKind:    identity.ArtifactKind,
			ArtifactSubpath: identity.ArtifactSubpath,
			Language:        identity.Language,
			UpdatePolicy:    updatePolicy,
			Snapshot:        refreshSnapshot,
			LatestTag:       versionInfo.LatestTag,
			LatestRelease:   versionInfo.LatestRelease,
			ModuleVersion:   versionInfo.ModuleVersion,
			GitDescribe:     versionInfo.GitDescribe,
		}
		switch strings.TrimSpace(mode) {
		case core.EnrichmentModeEmbeddingsOnly:
			refreshUpdate.LastEmbeddingCommit = commit
		case core.EnrichmentModeFull:
			refreshUpdate.LastEnrichmentCommit = commit
		default:
			refreshUpdate.LastStructuralCommit = commit
		}
		if err := applyRepoSummaryDocs(&refreshUpdate, repoRoot); err != nil {
			return err
		}
		if _, err := updateRepoIngestMetadata(ctx, storage, artifactRef, refreshUpdate); err != nil {
			return err
		}
		inspectLogger.Info(
			"inspect duplicate commit already satisfied; refreshed metadata",
			"artifact_ref", artifactRef.String(),
			"commit", commit,
			"ingest_snapshot", refreshSnapshot,
			"latest_release", versionInfo.LatestRelease,
			"latest_tag", versionInfo.LatestTag,
		)
		if err := verifyExplicitBranchStructuralCommit(ctx, storage, artifactRef, options.Branch, commit); err != nil {
			return err
		}
		success = true
		return nil
	}
	if err := ensureCommitNotInIngestLedger(mode, metadata.IngestSnapshotLedger, commit); err != nil {
		return err
	}
	if err := ensureCommitMonotonic(ctx, repoRoot, mode, lastCommitForMode(metadata, mode), commit); err != nil {
		return err
	}
	if err := storage.InstallSchema(ctx); err != nil {
		return fmt.Errorf("install schema: %w", err)
	}

	diffClient := gogit.New()
	plan, err := planStructuralIngest(ctx, repoRoot, artifactRef, commit, metadata, storage, diffClient)
	if err != nil {
		return err
	}
	versionInfo, err := buildRepoVersionInfo(ctx, repoRoot, artifactID, commit, latestTag, latestRelease)
	if err != nil {
		return err
	}
	backfillIngest, err := isBackfillCommit(ctx, repoRoot, metadata.LastStructuralCommit, commit)
	if err != nil {
		return err
	}
	activateAfterIngest := !backfillIngest
	req := structural.Request{
		ArtifactRef:  artifactRef,
		SourceID:     identity.SourceID,
		SourceKind:   identity.SourceKind,
		ArtifactKind: identity.ArtifactKind,
		Language:     identity.Language,
		RootDir:      repoRoot,
		FullSnapshot: plan.FromRev == "",
		RunID:        runID,
		Version: core.VersionInterval{
			Start: versionInfo.VersionOrdinal,
			End:   maxInt64(),
		},
		Snapshot: core.VersionInterval{
			Start: plan.Snapshot,
			End:   maxInt64(),
		},
		VersionSemverStr: versionInfo.VersionSemverStr,
		VersionTimestamp: versionInfo.CommitTimestamp,
		Commit:           commit,
	}
	batch := core.StructuralBatch{}
	batchSummary := structural.MaterializationSummary{}
	if plan.RunStructural {
		parser := treesitter.New()
		prefetchCtx := ctx
		if config.LSP.Timeout > 0 {
			var prefetchCancel context.CancelFunc
			prefetchCtx, prefetchCancel = context.WithTimeout(ctx, config.LSP.Timeout)
			defer prefetchCancel()
		}
		prefetchDeps, err := shouldPrefetchModuleDependencies(repoRoot, inspectLogger)
		if err != nil {
			return err
		}
		if prefetchDeps {
			if err := prefetchGoModuleDependencies(prefetchCtx, repoRoot, config.LSP.CacheDir, disableWorkspace, inspectLogger); err != nil {
				return fmt.Errorf("prefetch module dependencies: %w", err)
			}
		}
		lspCtx := ctx
		if config.LSP.Timeout > 0 {
			var lspCancel context.CancelFunc
			lspCtx, lspCancel = context.WithTimeout(ctx, config.LSP.Timeout)
			defer lspCancel()
		}
		debugLogging := enableDeepGoplsDebugLogging(config)
		lspClient, err := gopls.New(
			lspCtx,
			repoRoot,
			gopls.WithCacheDir(config.LSP.CacheDir),
			gopls.WithLogger(inspectLogger),
			gopls.WithDebugLogging(debugLogging),
			gopls.WithEnvOverrides(goToolEnvOverrides(disableWorkspace)),
		)
		if err != nil {
			return err
		}
		defer func() {
			_ = lspClient.Close()
		}()
		service, err := structural.NewService(parser, lspClient, storage, inspectLogger)
		if err != nil {
			return err
		}
		inspectLogger.Info("running inspect ingest", "repo_root", repoRoot, "branch", branch, "commit", commit, "run_id", runID)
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
			req.DisableWorkspace = disableWorkspace
			ingestResult, ingestErr := service.IngestWithResult(ctx, req)
			err = ingestErr
			if err == nil {
				batch = ingestResult.Batch
				batchSummary = ingestResult.Summary
			}
		} else {
			runner, runnerErr := structural.NewRunner(diffClient, service)
			if runnerErr != nil {
				return runnerErr
			}
			req.DisableWorkspace = disableWorkspace
			ingestResult, ingestErr := runner.IngestRangeWithResult(ctx, repoRoot, plan.FromRev, plan.ToRev, req)
			err = ingestErr
			if err == nil {
				batch = ingestResult.Batch
				batchSummary = ingestResult.Summary
			}
		}
		if err != nil {
			return err
		}
	}
	if plan.Snapshot == 0 && !plan.RunStructural {
		return fmt.Errorf("no structural snapshot available for %s", artifactRef.String())
	}
	metadataUpdate := buildStructuralIngestMetadataUpdate(identity, updatePolicy, plan.Snapshot, commit, versionInfo)
	if err := applyRepoSummaryDocs(&metadataUpdate, repoRoot); err != nil {
		return err
	}
	if _, err := updateRepoIngestMetadata(ctx, storage, artifactRef, metadataUpdate); err != nil {
		return err
	}
	if err := verifyExplicitBranchStructuralCommit(ctx, storage, artifactRef, options.Branch, commit); err != nil {
		return err
	}
	inspectLogger.Info("inspect ingest complete", "commit", commit, "ingest_snapshot", plan.Snapshot, "module_version", versionInfo.ModuleVersion, "git_describe", versionInfo.GitDescribe, "latest_release", versionInfo.LatestRelease, "latest_tag", versionInfo.LatestTag)
	if plan.RunStructural {
		logStructuralMaterializationSummary(inspectLogger, artifactRef, runID, batchSummary)
	}
	if strings.TrimSpace(mode) == core.EnrichmentModeStructuralOnly {
		now := time.Now().UTC()
		if activateAfterIngest {
			if err := activateSnapshot(ctx, storage, target.Addr, inspectLogger, activation.ActivateRequest{
				ArtifactRef:   artifactRef,
				RunID:         runID,
				VersionStart:  plan.Snapshot,
				TargetCommit:  commit,
				DefaultBranch: branch,
				Now:           now,
			}); err != nil {
				return err
			}
		} else if strings.TrimSpace(runID) != "" {
			if err := storage.ClearRunID(ctx, artifactRef, runID); err != nil {
				return err
			}
		}
		if activateAfterIngest {
			if _, err := updateRepoEnrichmentMetadata(ctx, storage, artifactRef, repoEnrichmentUpdate{
				Mode:           core.EnrichmentModeStructuralOnly,
				Status:         core.EnrichmentStatusSkipped,
				StartedAt:      now,
				EndedAt:        now,
				EmbeddingModel: "",
			}); err != nil {
				return err
			}
		}
		if err := maybeRenderInspectCompletionSummary(options, artifactRef, runID, core.EnrichmentModeStructuralOnly, plan.Snapshot, commit, nil, nil); err != nil {
			return err
		}
		success = true
		return nil
	}
	runTotals, runCalls, err := r.runInspectEnrichment(ctx, req, batch, options, target, storage, activateAfterIngest, false, inspectLogger, mode)
	if err != nil {
		return err
	}
	commitUpdate := repoIngestUpdate{
		SourceID:             identity.SourceID,
		SourceKind:           identity.SourceKind,
		SourceURL:            identity.SourceURL,
		ArtifactKind:         identity.ArtifactKind,
		ArtifactSubpath:      identity.ArtifactSubpath,
		Language:             identity.Language,
		UpdatePolicy:         updatePolicy,
		LastStructuralCommit: "",
	}
	switch strings.TrimSpace(mode) {
	case core.EnrichmentModeEmbeddingsOnly:
		commitUpdate.LastEmbeddingCommit = commit
	case core.EnrichmentModeFull:
		commitUpdate.LastEnrichmentCommit = commit
	}
	if commitUpdate.LastEmbeddingCommit != "" || commitUpdate.LastEnrichmentCommit != "" {
		if _, err := updateRepoIngestMetadata(ctx, storage, artifactRef, commitUpdate); err != nil {
			return err
		}
	}
	inspectLogger.Info("inspect run completed", appendRunCostLogFields([]any{
		"artifact_ref", artifactRef.String(),
		"run_id", runID,
		"mode", mode,
		"commit", commit,
		"ingest_snapshot", plan.Snapshot,
	}, runTotals)...)
	if err := maybeRenderInspectCompletionSummary(options, artifactRef, runID, mode, plan.Snapshot, commit, runTotals, runCalls); err != nil {
		return err
	}
	success = true
	return nil
}

// maybeRenderInspectCompletionSummary renders the final laslig inspect summary unless the caller explicitly suppresses it.
func maybeRenderInspectCompletionSummary(options inspectOptions, artifactRef core.ArtifactRef, runID string, mode string, snapshot int64, commit string, totals *core.RunCostTotals, calls []core.LLMCallRecord) error {
	if options.SuppressCompletionSummary {
		return nil
	}
	return renderInspectCompletionSummary(artifactRef, runID, mode, snapshot, commit, totals, calls)
}

// shouldNoOpAfterBranchBootstrap reports whether a copied branch lineage already satisfies the requested inspect work.
func shouldNoOpAfterBranchBootstrap(metadata core.ArtifactMetadata, mode string, commit string) bool {
	if !metadataHasStructuralCommit(metadata, commit) {
		return false
	}
	_, ok := resumeSnapshotForIncompleteFullEnrichment(metadata, mode, commit)
	return !ok
}

// inspectDgraphTarget captures the resolved Dgraph graph selection for inspect.
type inspectDgraphTarget struct {
	GraphRef string // GraphRef is the optional graph registry key.
	Addr     string // Addr is the resolved Dgraph gRPC address.
}

// resolveInspectDgraphTarget resolves the Dgraph address for an inspect run.
func resolveInspectDgraphTarget(config core.Config, options inspectOptions) (inspectDgraphTarget, error) {
	graphRef := strings.TrimSpace(options.GraphRef)
	addrOverride := strings.TrimSpace(options.DgraphAddr)
	if graphRef != "" && addrOverride != "" {
		return inspectDgraphTarget{}, fmt.Errorf("use either --graph or --dgraph-addr, not both")
	}
	addr := addrOverride
	if graphRef != "" {
		resolved, err := resolveGraphDgraphAddr(config, graphRef)
		if err != nil {
			return inspectDgraphTarget{}, err
		}
		addr = resolved
	}
	if addr == "" {
		addr = strings.TrimSpace(config.Dgraph.Addr)
	}
	if addr == "" {
		return inspectDgraphTarget{}, fmt.Errorf("dgraph address is empty")
	}
	return inspectDgraphTarget{GraphRef: graphRef, Addr: addr}, nil
}

// resolveGraphDgraphAddr resolves a Dgraph address for a named graph.
func resolveGraphDgraphAddr(config core.Config, graphRef string) (string, error) {
	graphRef = strings.TrimSpace(graphRef)
	if graphRef == "" {
		return "", fmt.Errorf("graph ref is empty")
	}
	if graphRef == "local" {
		addr := strings.TrimSpace(config.Dgraph.Addr)
		if addr == "" {
			return "", fmt.Errorf("graph %q missing dgraph addr", graphRef)
		}
		return addr, nil
	}
	if config.Graphs == nil {
		return "", fmt.Errorf("graph %q not found", graphRef)
	}
	graph, ok := config.Graphs[graphRef]
	if !ok {
		return "", fmt.Errorf("graph %q not found", graphRef)
	}
	backend := strings.TrimSpace(graph.Backend)
	if backend == "" {
		if strings.TrimSpace(graph.BaseURL) != "" {
			backend = "hylla"
		} else {
			backend = "dgraph"
		}
	}
	if backend != "dgraph" {
		return "", fmt.Errorf("graph %q backend %q is not dgraph", graphRef, backend)
	}
	addr := strings.TrimSpace(graph.Addr)
	if addr == "" {
		addr = strings.TrimSpace(config.Dgraph.Addr)
	}
	if addr == "" {
		return "", fmt.Errorf("graph %q missing dgraph addr", graphRef)
	}
	return addr, nil
}

// startInspectDgraph starts a Dgraph Docker container for inspect if needed.
func startInspectDgraph(ctx context.Context, target inspectDgraphTarget, overrides dgraphStartOptions) (dgraphDockerInstance, error) {
	graphTarget := dgraphGraphTarget{
		Name: target.GraphRef,
		Addr: target.Addr,
	}
	options, err := dgraphDockerOptionsForTarget(graphTarget, overrides)
	if err != nil {
		return dgraphDockerInstance{}, err
	}
	return startDgraphDocker(ctx, options)
}

// parseInspectArgs parses inspect subcommand flags.
func parseInspectArgs(args []string) (inspectOptions, error) {
	var options inspectOptions
	fs := flag.NewFlagSet("inspect", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.StringVar(&options.SourceDir, "source-dir", "", "Path to the source root (default: cwd)")
	fs.StringVar(&options.SourceURL, "source-url", "", "GitHub source URL to ingest (https://github.com/org/repo.git)")
	fs.StringVar(&options.ArtifactID, "artifact-id", "", "Artifact ID override (default: canonical source repo id when available)")
	fs.StringVar(&options.Branch, "branch", "", "Branch name override (default: git branch or main)")
	fs.StringVar(&options.Commit, "commit", "", "Commit hash override (default: git HEAD)")
	fs.StringVar(&options.Ref, "ref", "", "Git ref override (tag/branch/commit)")
	fs.StringVar(&options.Version, "version", "", "Semver tag override")
	fs.StringVar(&options.RunID, "run-id", "", "Run ID override (default: inspect-<timestamp>)")
	fs.StringVar(&options.EnrichmentMode, "enrichment-mode", "", "Select structural_only|embeddings_only|full_enrichment")
	fs.BoolVar(&options.Interactive, "interactive", true, "Prompt for version selection when missing")
	fs.StringVar(&options.GraphRef, "graph", "", "Graph registry key to ingest into (dgraph only)")
	fs.StringVar(&options.DgraphAddr, "dgraph-addr", "", "Dgraph gRPC address override (default: config)")
	fs.BoolVar(&options.DgraphStart.Enabled, "dgraph-start", false, "Start a Dgraph Docker container before ingest")
	fs.StringVar(&options.DgraphStart.Name, "dgraph-name", "", "Dgraph Docker container name override")
	fs.IntVar(&options.DgraphStart.GRPCPort, "dgraph-grpc-port", 0, "Dgraph gRPC host port override")
	fs.IntVar(&options.DgraphStart.HTTPPort, "dgraph-http-port", 0, "Dgraph HTTP host port override")
	fs.StringVar(&options.DgraphStart.Image, "dgraph-image", "", "Dgraph Docker image override")
	fs.StringVar(&options.DgraphStart.Volume, "dgraph-volume", "", "Dgraph Docker volume name override")
	fs.StringVar(&options.SummaryProvider, "summary-provider", "", "Summary provider override (providers registry key)")
	fs.StringVar(&options.SummaryModel, "summary-model", "", "Summary model override (default: config)")
	fs.StringVar(&options.EmbeddingModel, "embedding-model", "", "Embedding model override (default: config)")
	if err := fs.Parse(args); err != nil {
		return inspectOptions{}, err
	}
	return options, nil
}

// resolveInspectEnrichmentMode resolves inspect-mode defaults while preserving explicit overrides.
func resolveInspectEnrichmentMode(value string, config core.Config) (string, error) {
	mode := strings.TrimSpace(value)
	if mode == "" {
		mode = strings.TrimSpace(config.Ingest.EnrichmentMode)
	}
	if mode == "" {
		mode = core.EnrichmentModeEmbeddingsOnly
	}
	switch mode {
	case core.EnrichmentModeStructuralOnly, core.EnrichmentModeEmbeddingsOnly, core.EnrichmentModeFull:
		return mode, nil
	default:
		return "", fmt.Errorf("invalid enrichment_mode %q", mode)
	}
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
	return projectpath.FindRepoRoot(path)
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

// resolveEffectiveRepoRoot narrows repo processing to the selected module root for module-prefixed tags.
func resolveEffectiveRepoRoot(repoRoot string, requestedRef string, logger ports.Logger) (string, error) {
	repoRoot = strings.TrimSpace(repoRoot)
	requestedRef = strings.TrimSpace(requestedRef)
	if repoRoot == "" || requestedRef == "" {
		return repoRoot, nil
	}
	parsed, ok := parseSemverTag(requestedRef)
	if !ok || strings.TrimSpace(parsed.Prefix) == "" {
		return repoRoot, nil
	}
	moduleRoot, modulePath, found, err := resolveModuleRootForTagPrefix(repoRoot, parsed.Prefix)
	if err != nil {
		return "", err
	}
	if !found {
		if logger != nil {
			logger.Debug("module tag prefix did not resolve to a nested module root; using repo root", "tag", requestedRef, "module_prefix", parsed.Prefix, "repo_root", repoRoot)
		}
		return repoRoot, nil
	}
	if logger != nil {
		logger.Info("module tag resolved to nested module root", "tag", requestedRef, "module_prefix", parsed.Prefix, "module_root", moduleRoot, "module_path", modulePath)
	}
	return moduleRoot, nil
}

// shouldDisableWorkspaceForModuleRoot reports whether a nested module ingest should ignore an ancestor go.work.
func shouldDisableWorkspaceForModuleRoot(repoRoot string, moduleRoot string, logger ports.Logger) (bool, error) {
	repoRoot = strings.TrimSpace(repoRoot)
	moduleRoot = strings.TrimSpace(moduleRoot)
	if repoRoot == "" || moduleRoot == "" || repoRoot == moduleRoot {
		return false, nil
	}
	absModuleRoot, err := filepath.Abs(moduleRoot)
	if err != nil {
		return false, fmt.Errorf("abs module root: %w", err)
	}
	goWorkPath, ok, err := nearestAncestorGoWork(absModuleRoot)
	if err != nil || !ok {
		return false, err
	}
	listed, err := goWorkListsModule(goWorkPath, absModuleRoot)
	if err != nil {
		return false, err
	}
	if listed {
		return false, nil
	}
	if logger != nil {
		logger.Info(
			"nested module ingest disabling workspace mode",
			"module_root", absModuleRoot,
			"go_work", goWorkPath,
		)
	}
	return true, nil
}

// nearestAncestorGoWork finds the closest ancestor go.work above moduleRoot.
func nearestAncestorGoWork(moduleRoot string) (string, bool, error) {
	moduleRoot = strings.TrimSpace(moduleRoot)
	if moduleRoot == "" {
		return "", false, nil
	}
	dir := filepath.Clean(filepath.Dir(moduleRoot))
	for {
		goWorkPath := filepath.Join(dir, "go.work")
		if fileExists(goWorkPath) {
			return goWorkPath, true, nil
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return "", false, nil
		}
		dir = parent
	}
}

// goWorkListsModule reports whether a go.work file includes the provided module root in a use directive.
func goWorkListsModule(goWorkPath string, moduleRoot string) (bool, error) {
	goWorkPath = strings.TrimSpace(goWorkPath)
	moduleRoot = strings.TrimSpace(moduleRoot)
	if goWorkPath == "" || moduleRoot == "" {
		return false, nil
	}
	file, err := os.Open(goWorkPath)
	if err != nil {
		return false, fmt.Errorf("open go.work: %w", err)
	}
	defer func() {
		_ = file.Close()
	}()
	goWorkDir := filepath.Dir(goWorkPath)
	scanner := bufio.NewScanner(file)
	inUseBlock := false
	for scanner.Scan() {
		line := strings.TrimSpace(stripLineComment(scanner.Text()))
		if line == "" {
			continue
		}
		switch {
		case inUseBlock && line == ")":
			inUseBlock = false
			continue
		case inUseBlock:
			listed, err := goWorkEntryMatches(goWorkDir, line, moduleRoot)
			if err != nil {
				return false, err
			}
			if listed {
				return true, nil
			}
		case line == "use(" || line == "use (":
			inUseBlock = true
		case strings.HasPrefix(line, "use "):
			entry := strings.TrimSpace(strings.TrimPrefix(line, "use"))
			listed, err := goWorkEntryMatches(goWorkDir, entry, moduleRoot)
			if err != nil {
				return false, err
			}
			if listed {
				return true, nil
			}
		}
	}
	if err := scanner.Err(); err != nil {
		return false, fmt.Errorf("scan go.work: %w", err)
	}
	return false, nil
}

// goWorkEntryMatches reports whether one go.work use entry resolves to the module root.
func goWorkEntryMatches(goWorkDir string, entry string, moduleRoot string) (bool, error) {
	entry = strings.Trim(strings.TrimSpace(entry), "\"`")
	if entry == "" {
		return false, nil
	}
	resolved := entry
	if !filepath.IsAbs(resolved) {
		resolved = filepath.Join(goWorkDir, filepath.FromSlash(entry))
	}
	absResolved, err := filepath.Abs(resolved)
	if err != nil {
		return false, fmt.Errorf("abs go.work entry: %w", err)
	}
	absModuleRoot, err := filepath.Abs(moduleRoot)
	if err != nil {
		return false, fmt.Errorf("abs module root: %w", err)
	}
	return filepath.Clean(absResolved) == filepath.Clean(absModuleRoot), nil
}

// stripLineComment removes go.work line comments before directive parsing.
func stripLineComment(line string) string {
	if idx := strings.Index(line, "//"); idx >= 0 {
		return line[:idx]
	}
	return line
}

// goToolEnvOverrides builds environment overrides for Go tooling used by inspect.
func goToolEnvOverrides(disableWorkspace bool) map[string]string {
	if !disableWorkspace {
		return nil
	}
	return map[string]string{"GOWORK": "off"}
}

// shouldPrefetchModuleDependencies reports whether Hylla can safely hydrate module deps before package loading.
func shouldPrefetchModuleDependencies(repoRoot string, logger ports.Logger) (bool, error) {
	goModPath := filepath.Join(strings.TrimSpace(repoRoot), "go.mod")
	file, err := os.Open(goModPath)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return false, nil
		}
		return false, fmt.Errorf("open go.mod for dependency prefetch: %w", err)
	}
	defer func() {
		_ = file.Close()
	}()

	scanner := bufio.NewScanner(file)
	inReplaceBlock := false
	for scanner.Scan() {
		line := strings.TrimSpace(stripLineComment(scanner.Text()))
		switch {
		case line == "":
			continue
		case line == "replace (" || line == "replace(":
			inReplaceBlock = true
			continue
		case inReplaceBlock && line == ")":
			inReplaceBlock = false
			continue
		}
		if strings.HasPrefix(line, "replace ") {
			line = strings.TrimSpace(strings.TrimPrefix(line, "replace"))
		} else if !inReplaceBlock {
			continue
		}
		parts := strings.SplitN(line, "=>", 2)
		if len(parts) != 2 {
			continue
		}
		targetFields := strings.Fields(strings.TrimSpace(parts[1]))
		if len(targetFields) == 0 {
			continue
		}
		target := targetFields[0]
		if !isLocalReplaceTarget(target) {
			continue
		}
		if logger != nil {
			logger.Debug("skipping module dependency prefetch for local replace target", "repo_root", repoRoot, "replace_target", target)
		}
		return false, nil
	}
	if err := scanner.Err(); err != nil {
		return false, fmt.Errorf("scan go.mod for dependency prefetch: %w", err)
	}
	return true, nil
}

// isLocalReplaceTarget reports whether a go.mod replace target points at the local filesystem.
func isLocalReplaceTarget(target string) bool {
	target = strings.TrimSpace(target)
	if target == "" {
		return false
	}
	if filepath.IsAbs(target) {
		return true
	}
	return target == "." || target == ".." || strings.HasPrefix(target, "./") || strings.HasPrefix(target, "../")
}

// resolveModuleRootForTagPrefix matches one module-prefixed tag to a checked-out nested module root.
func resolveModuleRootForTagPrefix(repoRoot string, prefix string) (string, string, bool, error) {
	repoRoot = strings.TrimSpace(repoRoot)
	prefix = strings.TrimSpace(prefix)
	if repoRoot == "" || prefix == "" {
		return "", "", false, nil
	}
	directRoot := filepath.Join(repoRoot, filepath.FromSlash(prefix))
	if fileExists(filepath.Join(directRoot, "go.mod")) {
		modulePath, err := modulePathFromGoMod(directRoot)
		if err != nil {
			return "", "", false, err
		}
		return directRoot, modulePath, true, nil
	}
	moduleRoots, err := collectModuleRoots(repoRoot)
	if err != nil {
		return "", "", false, err
	}
	type candidate struct {
		root       string
		modulePath string
		score      int
		rel        string
	}
	var best candidate
	for _, moduleRoot := range moduleRoots {
		modulePath, err := modulePathFromGoMod(moduleRoot)
		if err != nil {
			continue
		}
		rel, err := filepath.Rel(repoRoot, moduleRoot)
		if err != nil {
			continue
		}
		rel = filepath.ToSlash(strings.TrimSpace(rel))
		if rel == "." {
			rel = ""
		}
		score := moduleRootMatchScore(rel, modulePath, prefix)
		if score <= 0 {
			continue
		}
		if score > best.score || (score == best.score && betterModuleRootMatch(rel, best.rel)) {
			best = candidate{
				root:       moduleRoot,
				modulePath: modulePath,
				score:      score,
				rel:        rel,
			}
		}
	}
	if best.score == 0 {
		return "", "", false, nil
	}
	return best.root, best.modulePath, true, nil
}

// collectModuleRoots returns all nested directories under repoRoot that define a go.mod.
func collectModuleRoots(repoRoot string) ([]string, error) {
	repoRoot = strings.TrimSpace(repoRoot)
	if repoRoot == "" {
		return nil, fmt.Errorf("repo root is empty")
	}
	roots := make([]string, 0, 8)
	err := filepath.WalkDir(repoRoot, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if entry.IsDir() {
			if path != repoRoot && shouldSkipDir(entry.Name()) {
				return filepath.SkipDir
			}
			if path != repoRoot && fileExists(filepath.Join(path, "go.mod")) {
				roots = append(roots, path)
				return filepath.SkipDir
			}
			return nil
		}
		if entry.Name() != "go.mod" {
			return nil
		}
		if filepath.Dir(path) == repoRoot {
			return nil
		}
		roots = append(roots, filepath.Dir(path))
		return nil
	})
	if err != nil {
		return nil, fmt.Errorf("walk module roots: %w", err)
	}
	sort.Strings(roots)
	return roots, nil
}

// moduleRootMatchScore ranks how well one nested module root matches a module tag prefix.
func moduleRootMatchScore(relativeRoot string, modulePath string, prefix string) int {
	relativeRoot = strings.TrimSpace(relativeRoot)
	modulePath = strings.TrimSpace(modulePath)
	prefix = strings.TrimSpace(prefix)
	score := 0
	switch {
	case relativeRoot != "" && relativeRoot == prefix:
		score += 100
	case relativeRoot != "" && strings.HasSuffix(relativeRoot, "/"+prefix):
		score += 80
	case relativeRoot != "" && strings.HasSuffix(prefix, "/"+relativeRoot):
		score += 60
	}
	switch {
	case modulePath == prefix:
		score += 120
	case modulePath != "" && strings.HasSuffix(modulePath, "/"+prefix):
		score += 100
	case relativeRoot != "" && modulePath != "" && strings.HasSuffix(modulePath, "/"+relativeRoot):
		score += 20
	}
	return score
}

// betterModuleRootMatch breaks equal-score ties in favor of shorter relative paths, then lexical order.
func betterModuleRootMatch(left string, right string) bool {
	if strings.TrimSpace(right) == "" {
		return true
	}
	leftDepth := strings.Count(strings.TrimSpace(left), "/")
	rightDepth := strings.Count(strings.TrimSpace(right), "/")
	if leftDepth != rightDepth {
		return leftDepth < rightDepth
	}
	return strings.TrimSpace(left) < strings.TrimSpace(right)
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
	unlock := lockGitCommand()
	defer unlock()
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
			if path != repoRoot && fileExists(filepath.Join(path, "go.mod")) {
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
func (r *Runner) runInspectEnrichment(ctx context.Context, req structural.Request, batch core.StructuralBatch, options inspectOptions, target inspectDgraphTarget, storage ports.StoragePort, activateAfterIngest bool, allowSnapshotFallback bool, logger ports.Logger, mode string) (*core.RunCostTotals, []core.LLMCallRecord, error) {
	if r == nil {
		return nil, nil, fmt.Errorf("runner is nil")
	}
	if strings.TrimSpace(target.Addr) == "" {
		return nil, nil, fmt.Errorf("dgraph address is empty")
	}
	if logger == nil {
		logger = r.logger
	}

	factory := newProviderFactory(logger, r.config)
	embeddingModel := resolveEmbeddingModel(options, r.config)
	var runTotals *core.RunCostTotals
	var runCalls []core.LLMCallRecord
	enrichmentStart := time.Now().UTC()
	if _, err := updateRepoEnrichmentMetadata(ctx, storage, req.ArtifactRef, repoEnrichmentUpdate{
		Mode:           mode,
		Status:         core.EnrichmentStatusRunning,
		StartedAt:      enrichmentStart,
		EmbeddingModel: embeddingModel,
	}); err != nil {
		return nil, nil, err
	}
	blockIDs, packageIDs, projectIDs, err := resolveEnrichmentIDs(ctx, storage, req.ArtifactRef, req.Snapshot.Start, batch, allowSnapshotFallback)
	if err != nil {
		return nil, nil, err
	}
	var modelMeta *core.EnrichmentModel
	switch strings.TrimSpace(mode) {
	case core.EnrichmentModeEmbeddingsOnly:
		logger.Info("running inspect embeddings", "artifact_ref", req.ArtifactRef.String(), "run_id", req.RunID)
		report, err := runEmbeddingsOnlyWithSharedPostStructuralForCLI(ctx, storage, target.Addr, logger, r.config, req, embeddingModel, blockIDs, packageIDs, projectIDs, nil)
		if err != nil {
			r.updateRepoEnrichmentMetadataBestEffort(ctx, storage, req.ArtifactRef, repoEnrichmentUpdate{
				Mode:           mode,
				Status:         core.EnrichmentStatusFailed,
				Error:          err,
				StartedAt:      enrichmentStart,
				EndedAt:        time.Now().UTC(),
				EmbeddingModel: embeddingModel,
			})
			return nil, nil, err
		}
		runTotals = &report.LatestRun
		runCalls = append([]core.LLMCallRecord(nil), report.Calls...)
	case core.EnrichmentModeFull:
		embeddingRef, err := resolveEmbeddingProviderRef(r.config)
		if err != nil {
			return nil, nil, err
		}
		embedder, err := factory.buildEmbeddingProvider(embeddingRef)
		if err != nil {
			return nil, nil, err
		}
		summaryRef, err := resolveSummaryProviderRef(options, r.config)
		if err != nil {
			return nil, nil, err
		}
		summarizer, summaryMeta, err := factory.buildSummaryProvider(summaryRef)
		if err != nil {
			return nil, nil, err
		}
		summaryProvider := summaryMeta.Provider
		summaryInterface := summaryMeta.Interface
		summaryModel := resolveSummaryModel(options, r.config)
		model := core.EnrichmentModel{
			Provider:    summaryProvider,
			Interface:   summaryInterface,
			Model:       summaryModel,
			Version:     r.config.Enrichment.Version,
			Temperature: r.config.Enrichment.Temperature,
		}
		modelMeta = &model

		ledgerClient, err := dgraphstore.Open(target.Addr)
		if err != nil {
			return nil, nil, fmt.Errorf("ledger client: %w", err)
		}
		defer func() {
			_ = ledgerClient.Close()
		}()
		ledger, err := dgraphledger.NewLedger(ledgerClient)
		if err != nil {
			return nil, nil, fmt.Errorf("ledger: %w", err)
		}
		templates, err := prompts.NewTemplateStore()
		if err != nil {
			return nil, nil, fmt.Errorf("template store: %w", err)
		}
		service, err := enrichment.NewService(storage, ledger, summarizer, embedder, templates, loadStructuredModelAllowlistFallback(logger), logger)
		if err != nil {
			return nil, nil, fmt.Errorf("enrichment service: %w", err)
		}
		if err := service.CreateTasks(ctx, enrichment.CreateTasksRequest{
			ArtifactRef:  req.ArtifactRef,
			RunID:        req.RunID,
			VersionStart: req.Snapshot.Start,
			BlockIDs:     blockIDs,
			PackageIDs:   packageIDs,
			ProjectIDs:   projectIDs,
		}); err != nil {
			r.updateRepoEnrichmentMetadataBestEffort(ctx, storage, req.ArtifactRef, repoEnrichmentUpdate{
				Mode:           mode,
				Status:         core.EnrichmentStatusFailed,
				Error:          err,
				StartedAt:      enrichmentStart,
				EndedAt:        time.Now().UTC(),
				EmbeddingModel: embeddingModel,
			})
			return nil, nil, fmt.Errorf("create enrichment tasks: %w", err)
		}
		logger.Info("running inspect enrichment", "artifact_ref", req.ArtifactRef.String(), "run_id", req.RunID)
		report, err := service.Run(ctx, enrichment.Request{
			ArtifactRef:             req.ArtifactRef,
			RunID:                   req.RunID,
			VersionStart:            req.Snapshot.Start,
			SummaryProvider:         summaryProvider,
			SummaryInterface:        summaryInterface,
			SummaryVersion:          r.config.Enrichment.Version,
			SummaryModel:            summaryModel,
			SummaryMaxTokens:        r.config.Enrichment.MaxTokens,
			SummaryTemperature:      r.config.Enrichment.Temperature,
			SummaryRetryMax:         r.config.Enrichment.RetryMax,
			SummaryBudgetCalls:      r.config.Enrichment.BudgetCalls,
			EmbeddingModel:          embeddingModel,
			EmbeddingDimensions:     r.config.Embedding.Dimensions,
			EmbeddingRetryMax:       r.config.Embedding.RetryMax,
			EmbeddingBudgetCalls:    r.config.Embedding.BudgetCalls,
			EmbeddingBudgetInputs:   r.config.Embedding.BudgetInputs,
			EmbeddingMaxInputTokens: r.config.Embedding.MaxInputTokens,
			EmbeddingChunkTokens:    r.config.Embedding.ChunkTokens,
			EmbeddingOversizePolicy: r.config.Embedding.OversizePolicy,
			Timeout:                 resolveTimeout(r.config),
		})
		if err != nil {
			r.updateRepoEnrichmentMetadataBestEffort(ctx, storage, req.ArtifactRef, repoEnrichmentUpdate{
				Mode:           mode,
				Status:         core.EnrichmentStatusFailed,
				Error:          err,
				StartedAt:      enrichmentStart,
				EndedAt:        time.Now().UTC(),
				EmbeddingModel: embeddingModel,
			})
			return nil, nil, err
		}
		runTotals = &report.LatestRun
		runCalls = append([]core.LLMCallRecord(nil), report.Calls...)
	default:
		return nil, nil, fmt.Errorf("unknown enrichment_mode %q", mode)
	}
	activationNow := time.Now().UTC()
	if activateAfterIngest {
		if err := activateSnapshot(ctx, storage, target.Addr, logger, activation.ActivateRequest{
			ArtifactRef:   req.ArtifactRef,
			RunID:         req.RunID,
			VersionStart:  req.Snapshot.Start,
			TargetCommit:  req.Commit,
			DefaultBranch: req.ArtifactRef.Branch,
			Now:           activationNow,
		}); err != nil {
			r.updateRepoEnrichmentMetadataBestEffort(ctx, storage, req.ArtifactRef, repoEnrichmentUpdate{
				Mode:           mode,
				Status:         core.EnrichmentStatusFailed,
				Error:          err,
				StartedAt:      enrichmentStart,
				EndedAt:        time.Now().UTC(),
				EmbeddingModel: embeddingModel,
			})
			return nil, nil, err
		}
	} else if strings.TrimSpace(req.RunID) != "" {
		if err := storage.ClearRunID(ctx, req.ArtifactRef, req.RunID); err != nil {
			r.updateRepoEnrichmentMetadataBestEffort(ctx, storage, req.ArtifactRef, repoEnrichmentUpdate{
				Mode:           mode,
				Status:         core.EnrichmentStatusFailed,
				Error:          err,
				StartedAt:      enrichmentStart,
				EndedAt:        time.Now().UTC(),
				EmbeddingModel: embeddingModel,
			})
			return nil, nil, err
		}
	}
	if _, err := updateRepoEnrichmentMetadata(ctx, storage, req.ArtifactRef, repoEnrichmentUpdate{
		Mode:           mode,
		Model:          modelMeta,
		EmbeddingModel: embeddingModel,
		RunCostTotals:  runTotals,
		CallRecords:    runCalls,
		Status:         core.EnrichmentStatusComplete,
		StartedAt:      enrichmentStart,
		EndedAt:        activationNow,
	}); err != nil {
		return nil, nil, err
	}
	return runTotals, runCalls, nil
}

// updateRepoEnrichmentMetadataBestEffort updates enrichment metadata even when the primary run context has been canceled.
func (r *Runner) updateRepoEnrichmentMetadataBestEffort(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef, update repoEnrichmentUpdate) {
	if r == nil || storage == nil {
		return
	}
	updateCtx := ctx
	if updateCtx == nil || updateCtx.Err() != nil {
		timeoutCtx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		updateCtx = timeoutCtx
	}
	if _, err := updateRepoEnrichmentMetadata(updateCtx, storage, repoRef, update); err != nil {
		if r.logger != nil {
			r.logger.Warn(
				"inspect enrichment metadata update failed",
				"artifact_ref", repoRef.String(),
				"status", update.Status,
				"err", err,
			)
		}
	}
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
