// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"os"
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
	"github.com/evanmschultz/hylla/resources/prompts"
	"github.com/mark3labs/mcp-go/mcp"
	mcpserver "github.com/mark3labs/mcp-go/server"
)

// handleIngest schedules a repo ingest task.
func (s *mcpServer) handleIngest(ctx context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	if s == nil {
		return toolError(fmt.Errorf("mcp server is nil"))
	}
	var args ingestArgs
	if err := req.BindArguments(&args); err != nil {
		return toolError(fmt.Errorf("parse arguments: %w", err))
	}
	graph, err := s.registry.selectGraph(args.GraphRef)
	if err != nil {
		return toolError(err)
	}
	interactive := true
	if args.Interactive != nil {
		interactive = *args.Interactive
	}
	if interactive && strings.TrimSpace(args.SourceURL) != "" && strings.TrimSpace(args.Ref) == "" && strings.TrimSpace(args.Version) == "" {
		repo, err := parseGitHubRepoURL(args.SourceURL)
		if err != nil {
			return toolError(err)
		}
		latestRelease, err := latestGitHubRelease(ctx, repo.Owner, repo.Name)
		if err != nil {
			if s.logger != nil {
				s.logger.Warn("github latest release lookup failed", "err", err, "source_url", args.SourceURL)
			}
			latestRelease = ""
		}
		response := map[string]any{
			"status":         "needs_input",
			"reason":         "version_required",
			"source_url":     repo.CloneURL,
			"latest_release": latestRelease,
			"default_ref":    defaultArtifactRef(latestRelease, ""),
			"message":        "Provide a ref (commit hash recommended) or version tag to continue ingest.",
		}
		return toolResult(response)
	}
	notify := taskNotifierFromContext(s.logger, ctx)
	if args.Stream {
		task, err := s.tasks.StartInline(ctx, "ingest", notify, func(taskCtx context.Context, state *taskState) error {
			return s.runIngest(taskCtx, state, graph, args)
		})
		if err != nil {
			return toolError(err)
		}
		return toolResult(map[string]any{
			"task": task,
		})
	}
	task, err := s.tasks.Start(context.Background(), "ingest", notify, func(taskCtx context.Context, state *taskState) error {
		return s.runIngest(taskCtx, state, graph, args)
	})
	if err != nil {
		return toolError(err)
	}
	return toolResult(map[string]any{
		"task": task,
	})
}

// taskNotifierFromContext returns a notifier that emits MCP progress updates for a session.
func taskNotifierFromContext(logger ports.Logger, ctx context.Context) taskNotifier {
	server := mcpserver.ServerFromContext(ctx)
	return taskNotifierWithServer(logger, server, ctx)
}

// taskNotifierWithServer returns a notifier that emits MCP task progress for one server instance.
func taskNotifierWithServer(logger ports.Logger, server *mcpserver.MCPServer, ctx context.Context) taskNotifier {
	if server == nil {
		return nil
	}
	return func(task taskRecord) {
		payload := map[string]any{
			"task_id":  task.ID,
			"status":   task.Status,
			"progress": task.Progress,
			"total":    task.Total,
			"message":  task.Message,
			"error":    task.Error,
		}
		err := sendTaskProgressNotification(server, ctx, payload)
		if err != nil && logger != nil {
			logger.Warn("mcp notify failed", "err", err, "task_id", task.ID, "task_status", task.Status)
		}
	}
}

// sendTaskProgressNotification emits one task progress notification with multi-client fallback behavior.
func sendTaskProgressNotification(server *mcpserver.MCPServer, ctx context.Context, payload map[string]any) error {
	if server == nil {
		return fmt.Errorf("mcp server is nil")
	}
	if ctx == nil {
		ctx = context.Background()
	}
	if err := server.SendNotificationToClient(ctx, "hylla.task.progress", payload); err == nil {
		return nil
	}
	// Stateless fallback: best-effort broadcast to active clients.
	server.SendNotificationToAllClients("hylla.task.progress", payload)
	return nil
}

// runIngest executes a full ingest pipeline for MCP.
func (s *mcpServer) runIngest(ctx context.Context, state *taskState, graph *graphTarget, args ingestArgs) error {
	if s == nil {
		return fmt.Errorf("mcp server is nil")
	}
	if graph == nil {
		return fmt.Errorf("graph target is nil")
	}
	if strings.TrimSpace(args.SourceDir) == "" && strings.TrimSpace(args.SourceURL) == "" {
		return fmt.Errorf("source_dir or source_url is required")
	}
	runID := strings.TrimSpace(args.RunID)
	if runID == "" {
		runID = fmt.Sprintf("ingest-%s", time.Now().UTC().Format("20060102T150405Z"))
	}
	args.RunID = runID
	processID := runID
	if state != nil && strings.TrimSpace(state.id) != "" {
		processID = "inspect-task-" + strings.TrimSpace(state.id)
	}
	entry := inspectRuntimeRegistryInstance{
		ID:        processID,
		PID:       os.Getpid(),
		Kind:      "inspect",
		Title:     externalInspectTitleFromMCPArgs(args),
		Status:    "running",
		RunID:     runID,
		StartedAt: time.Now().UTC(),
	}
	if state != nil {
		entry.TaskID = strings.TrimSpace(state.id)
	}
	return runWithExternalInspectRuntime(ctx, s.logger, s.config, entry, func(processLogger ports.Logger) error {
		server := *s
		server.logger = processLogger
		return server.runIngestCore(ctx, state, graph, args)
	})
}

// runIngestCore executes a full ingest pipeline for MCP without external TUI runtime registration.
func (s *mcpServer) runIngestCore(ctx context.Context, state *taskState, graph *graphTarget, args ingestArgs) error {
	runID := strings.TrimSpace(args.RunID)
	state.Update(5, 100, "resolving repo source")
	tempBase := resolveIngestTempBase(s.config)
	source, err := resolveRepoSource(repoSourceOptions{
		SourceDir: args.SourceDir,
		SourceURL: args.SourceURL,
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
	remoteSource := strings.TrimSpace(args.SourceURL) != ""

	requestedRef := resolveRequestedRef(args.Ref, args.Version)
	if requestedRef == "" && source.State.Ref != "" {
		requestedRef = source.State.Ref
	}
	checkoutTargetRef := resolveCheckoutTargetRef(requestedRef, args.Branch, args.Commit, source.State.Ref)
	latestRelease := ""
	var latestTag string
	if remoteSource {
		release, err := latestGitHubRelease(ctx, source.Owner, source.Name)
		if err != nil {
			s.logger.Warn("github latest release lookup failed", "err", err, "source_url", source.SourceURL)
		} else {
			latestRelease = release
		}
	}
	latestRelease, latestSemver, err := resolveSelectableLatestVersion(ctx, repoRoot, resolveSelectableArtifactID(repoRoot, args.ArtifactID, source.ArtifactID), latestRelease)
	if err != nil {
		return err
	}
	versioned := supportsVersionSelection(latestRelease, latestSemver)
	if remoteSource && strings.TrimSpace(args.Version) != "" && !versioned {
		return fmt.Errorf("version tags are not available for this repo; use ref with a commit hash")
	}
	if remoteSource && requestedRef != "" && !versioned {
		if !isLikelyGitHash(requestedRef) {
			return fmt.Errorf("repo has no semver tags; use ref with a commit hash")
		}
	}
	if remoteSource {
		if checkoutTargetRef == "" {
			if !versioned {
				return fmt.Errorf("repo has no semver tags; provide ref with a commit hash")
			}
			requestedRef = defaultArtifactRef(latestRelease, latestSemver)
			checkoutTargetRef = resolveCheckoutTargetRef(requestedRef, args.Branch, args.Commit, source.State.Ref)
		}
		if checkoutTargetRef != "" {
			checkedCommit, err := checkoutRepoRef(repoRoot, checkoutTargetRef)
			if err != nil {
				return err
			}
			if checkedCommit != "" {
				args.Commit = checkedCommit
			}
		}
	}
	localTargetCommit := ""
	source, localTargetCommit, err = materializeLocalSourceTarget(ctx, source, remoteSource, runID, tempBase, requestedRef, args.Branch, args.Commit)
	if err != nil {
		return err
	}
	if strings.TrimSpace(args.Commit) == "" && strings.TrimSpace(localTargetCommit) != "" {
		args.Commit = strings.TrimSpace(localTargetCommit)
	}
	repoRoot = source.RepoRoot
	effectiveRepoRoot, err := resolveEffectiveRepoRoot(repoRoot, requestedRef, s.logger)
	if err != nil {
		return err
	}
	disableWorkspace, err := shouldDisableWorkspaceForModuleRoot(source.RepoRoot, effectiveRepoRoot, s.logger)
	if err != nil {
		return err
	}
	repoRoot = effectiveRepoRoot
	sourceID := strings.TrimSpace(source.SourceID)
	artifactID := resolveArtifactID(repoRoot, source.SourceRoot, args.ArtifactID, sourceID, s.logger)
	identity := deriveArtifactIdentity(source, artifactID, repoRoot)
	if checkoutTargetRef != "" {
		if err := updateTempArtifactState(source.TempDir, source.State, artifactID, checkoutTargetRef, args.Commit); err != nil {
			return err
		}
	}

	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return err
	}
	detectedBranch := ""
	detectedCommit := ""
	commit := strings.TrimSpace(args.Commit)
	commitExplicit := commit != ""
	if strings.TrimSpace(args.Branch) == "" || commit == "" {
		foundBranch, foundCommit, err := gitMetadata(ctx, repoRoot)
		if err != nil {
			s.logger.Warn("git metadata unavailable", "err", err)
		}
		if strings.TrimSpace(args.Branch) == "" {
			detectedBranch = strings.TrimSpace(foundBranch)
		}
		if commit == "" {
			detectedCommit = strings.TrimSpace(foundCommit)
		}
	}
	commit, err = resolveTargetCommitHash(ctx, repoRoot, commit, args.Branch, detectedCommit)
	if err != nil {
		return err
	}
	branch, err := resolveArtifactBranch(ctx, storage, artifactID, args.Branch, detectedBranch, s.logger)
	if err != nil {
		return err
	}
	tagBranch := resolveLatestTagBranch(args.Branch, detectedBranch, commitExplicit)
	latestTag, _, err = resolveModuleAwareLatestTags(ctx, source.RepoRoot, repoRoot, tagBranch)
	if err != nil {
		return err
	}

	state.Update(15, 100, "loading artifact metadata")
	repoRef := core.ArtifactRef{ArtifactID: artifactID, Branch: branch}
	updatePolicy := inferUpdatePolicyForIngest(repoRef, requestedRef, branch, commit, commitExplicit, latestRelease)
	rollbackBootstrappedBranchOnFailure := false
	defer func() {
		if success || !rollbackBootstrappedBranchOnFailure {
			return
		}
		if err := rollbackBootstrappedBranch(ctx, storage, graph.addr, s.logger, repoRef); err != nil && s.logger != nil {
			s.logger.Warn("rollback bootstrapped branch after ingest failure", "artifact_ref", repoRef.String(), "err", err)
		}
	}()
	metadata, metadataExists, err := storage.LoadArtifactMetadata(ctx, repoRef)
	if err != nil {
		return err
	}
	if err := ensureCleanWorktree(ctx, repoRoot); err != nil {
		return err
	}
	mode, err := resolveEnrichmentMode(args.EnrichmentMode, s.config)
	if err != nil {
		return err
	}
	bootstrapResult, err := tryBootstrapBranchBaseline(ctx, repoRoot, storage, graph.addr, s.logger, repoRef, commit, metadataExists)
	if err != nil {
		return err
	}
	if bootstrapResult.Applied {
		rollbackBootstrappedBranchOnFailure = true
		metadata, metadataExists, err = storage.LoadArtifactMetadata(ctx, repoRef)
		if err != nil {
			return err
		}
		if !metadataExists {
			return fmt.Errorf("branch bootstrap did not materialize metadata for %s", repoRef.String())
		}
		graph.setRepoMetadata(repoRef, metadata, true)
		if shouldNoOpAfterBranchBootstrap(metadata, mode, commit) {
			if updatePolicy != nil {
				updatedMeta, err := updateRepoIngestMetadata(ctx, storage, repoRef, repoIngestUpdate{UpdatePolicy: updatePolicy})
				if err != nil {
					return err
				}
				graph.setRepoMetadata(repoRef, updatedMeta, true)
			}
			if strings.TrimSpace(runID) != "" {
				if err := storage.ClearRunID(ctx, repoRef, runID); err != nil {
					return err
				}
			}
			s.logger.Info(
				"ingest noop after branch bootstrap",
				"artifact_ref", repoRef.String(),
				"commit", commit,
				"source", bootstrapResult.SourceRef.String(),
			)
			if err := verifyExplicitBranchStructuralCommit(ctx, storage, repoRef, args.Branch, commit); err != nil {
				return err
			}
			state.Update(100, 100, "ingest complete (no-op after branch bootstrap)")
			success = true
			return nil
		}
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
		updatedMeta, err := updateRepoIngestMetadata(ctx, storage, repoRef, refreshUpdate)
		if err != nil {
			return err
		}
		graph.setRepoMetadata(repoRef, updatedMeta, true)
		s.logger.Info(
			"ingest duplicate commit already satisfied; refreshed metadata",
			"artifact_ref", repoRef.String(),
			"commit", commit,
			"ingest_snapshot", refreshSnapshot,
			"latest_release", versionInfo.LatestRelease,
			"latest_tag", versionInfo.LatestTag,
		)
		if err := verifyExplicitBranchStructuralCommit(ctx, storage, repoRef, args.Branch, commit); err != nil {
			return err
		}
		state.Update(100, 100, "ingest complete (metadata refresh)")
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
	plan, err := planStructuralIngest(ctx, repoRoot, repoRef, commit, metadata, storage, diffClient)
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
		ArtifactRef:  repoRef,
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
		TargetGOOS:       strings.TrimSpace(args.TargetGOOS),
		TargetGOARCH:     strings.TrimSpace(args.TargetGOARCH),
		BuildTags:        append([]string(nil), args.BuildTags...),
		DisableWorkspace: disableWorkspace,
	}
	batch := core.StructuralBatch{}
	batchSummary := structural.MaterializationSummary{}
	if !plan.RunStructural {
		state.Update(45, 100, "no Go changes; skipping structural ingest")
	}
	if plan.RunStructural {
		state.Update(25, 100, "starting parser and LSP")
		parser := treesitter.New()
		prefetchCtx := ctx
		if s.config.LSP.Timeout > 0 {
			var prefetchCancel context.CancelFunc
			prefetchCtx, prefetchCancel = context.WithTimeout(ctx, s.config.LSP.Timeout)
			defer prefetchCancel()
		}
		prefetchDeps, err := shouldPrefetchModuleDependencies(repoRoot, s.logger)
		if err != nil {
			return err
		}
		if prefetchDeps {
			if err := prefetchGoModuleDependencies(prefetchCtx, repoRoot, s.config.LSP.CacheDir, disableWorkspace, s.logger); err != nil {
				return fmt.Errorf("prefetch module dependencies: %w", err)
			}
		}
		lspCtx := ctx
		if s.config.LSP.Timeout > 0 {
			var lspCancel context.CancelFunc
			lspCtx, lspCancel = context.WithTimeout(ctx, s.config.LSP.Timeout)
			defer lspCancel()
		}
		debugLogging := enableDeepGoplsDebugLogging(s.config)
		lspClient, err := gopls.New(
			lspCtx,
			repoRoot,
			gopls.WithCacheDir(s.config.LSP.CacheDir),
			gopls.WithLogger(s.logger),
			gopls.WithDebugLogging(debugLogging),
			gopls.WithEnvOverrides(goToolEnvOverrides(disableWorkspace)),
		)
		if err != nil {
			return err
		}
		defer func() {
			_ = lspClient.Close()
		}()
		service, err := structural.NewService(parser, lspClient, storage, s.logger)
		if err != nil {
			return err
		}
		state.Update(45, 100, "running structural ingest")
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
	if plan.Snapshot == 0 && plan.RunStructural {
		return fmt.Errorf("structural snapshot is empty")
	}
	if plan.Snapshot == 0 && !plan.RunStructural {
		return fmt.Errorf("no structural snapshot available for %s", repoRef.String())
	}
	metadataUpdate := buildStructuralIngestMetadataUpdate(identity, updatePolicy, plan.Snapshot, commit, versionInfo)
	if err := applyRepoSummaryDocs(&metadataUpdate, repoRoot); err != nil {
		return err
	}
	updatedMeta, err := updateRepoIngestMetadata(ctx, storage, repoRef, metadataUpdate)
	if err != nil {
		return err
	}
	if err := verifyExplicitBranchStructuralCommit(ctx, storage, repoRef, args.Branch, commit); err != nil {
		return err
	}
	graph.setRepoMetadata(repoRef, updatedMeta, true)
	if plan.RunStructural {
		logStructuralMaterializationSummary(s.logger, repoRef, req.RunID, batchSummary)
	}

	state.Update(65, 100, "running enrichment")
	var enrichmentModel *core.EnrichmentModel
	var runTotals *core.RunCostTotals
	var runCalls []core.LLMCallRecord
	embeddingModel := resolveEmbeddingModel(inspectOptions{}, s.config)
	enrichmentStart := time.Now().UTC()
	snapshot := plan.Snapshot
	allowSnapshotFallback := shouldAllowSnapshotFallback(plan, bootstrapResult.Applied)
	clearRunID := func() error {
		if strings.TrimSpace(req.RunID) == "" {
			return nil
		}
		return storage.ClearRunID(ctx, req.ArtifactRef, req.RunID)
	}
	switch mode {
	case core.EnrichmentModeStructuralOnly:
		embeddingModel = ""
		activationNow := time.Now().UTC()
		if activateAfterIngest {
			if err := activateSnapshot(ctx, storage, graph.addr, s.logger, activation.ActivateRequest{
				ArtifactRef:   req.ArtifactRef,
				RunID:         req.RunID,
				VersionStart:  snapshot,
				TargetCommit:  commit,
				DefaultBranch: branch,
				Now:           activationNow,
			}); err != nil {
				_ = s.updateRepoMetadata(ctx, graph, req.ArtifactRef, repoEnrichmentUpdate{
					Mode:           mode,
					Status:         core.EnrichmentStatusFailed,
					Error:          err,
					StartedAt:      enrichmentStart,
					EndedAt:        time.Now().UTC(),
					EmbeddingModel: embeddingModel,
				})
				return err
			}
		} else {
			if err := clearRunID(); err != nil {
				_ = s.updateRepoMetadata(ctx, graph, req.ArtifactRef, repoEnrichmentUpdate{
					Mode:           mode,
					Status:         core.EnrichmentStatusFailed,
					Error:          err,
					StartedAt:      enrichmentStart,
					EndedAt:        time.Now().UTC(),
					EmbeddingModel: embeddingModel,
				})
				return err
			}
		}
		state.Update(90, 100, "updating artifact metadata")
		if activateAfterIngest {
			if err := s.updateRepoMetadata(ctx, graph, req.ArtifactRef, repoEnrichmentUpdate{
				Mode:           mode,
				Status:         core.EnrichmentStatusSkipped,
				StartedAt:      enrichmentStart,
				EndedAt:        activationNow,
				EmbeddingModel: embeddingModel,
			}); err != nil {
				return err
			}
		}
		s.logger.Info("ingest complete", "artifact_ref", repoRef.String(), "commit", commit, "ingest_snapshot", plan.Snapshot, "module_version", versionInfo.ModuleVersion, "git_describe", versionInfo.GitDescribe, "latest_release", versionInfo.LatestRelease, "latest_tag", versionInfo.LatestTag)
		state.Update(100, 100, "ingest complete")
		success = true
		return nil
	case core.EnrichmentModeEmbeddingsOnly:
		if err := s.updateRepoMetadata(ctx, graph, req.ArtifactRef, repoEnrichmentUpdate{
			Mode:           mode,
			Status:         core.EnrichmentStatusRunning,
			StartedAt:      enrichmentStart,
			EmbeddingModel: embeddingModel,
		}); err != nil {
			return err
		}
		blockIDs, packageIDs, projectIDs, err := resolveEnrichmentIDs(ctx, storage, repoRef, snapshot, batch, allowSnapshotFallback)
		if err != nil {
			return err
		}
		progressReporter := newIngestProgressReporter(state, enrichmentProgressStart, enrichmentProgressSpan, core.ProgressPhaseEmbeddings)
		report, err := s.runEmbeddingsOnly(ctx, graph, req, blockIDs, packageIDs, projectIDs, progressReporter)
		if err != nil {
			_ = s.updateRepoMetadata(ctx, graph, req.ArtifactRef, repoEnrichmentUpdate{
				Mode:           mode,
				Status:         core.EnrichmentStatusFailed,
				Error:          err,
				StartedAt:      enrichmentStart,
				EndedAt:        time.Now().UTC(),
				EmbeddingModel: embeddingModel,
			})
			return err
		}
		runTotals = &report.LatestRun
		runCalls = append([]core.LLMCallRecord(nil), report.Calls...)
		if updated, err := updateRepoIngestMetadata(ctx, storage, repoRef, repoIngestUpdate{
			SourceID:            identity.SourceID,
			SourceKind:          identity.SourceKind,
			SourceURL:           identity.SourceURL,
			ArtifactKind:        identity.ArtifactKind,
			ArtifactSubpath:     identity.ArtifactSubpath,
			Language:            identity.Language,
			UpdatePolicy:        updatePolicy,
			LastEmbeddingCommit: commit,
		}); err != nil {
			return err
		} else {
			graph.setRepoMetadata(repoRef, updated, true)
		}
		if activateAfterIngest {
			activationNow := time.Now().UTC()
			if err := activateSnapshot(ctx, storage, graph.addr, s.logger, activation.ActivateRequest{
				ArtifactRef:   req.ArtifactRef,
				RunID:         req.RunID,
				VersionStart:  snapshot,
				TargetCommit:  commit,
				DefaultBranch: branch,
				Now:           activationNow,
			}); err != nil {
				_ = s.updateRepoMetadata(ctx, graph, req.ArtifactRef, repoEnrichmentUpdate{
					Mode:           mode,
					Status:         core.EnrichmentStatusFailed,
					Error:          err,
					StartedAt:      enrichmentStart,
					EndedAt:        time.Now().UTC(),
					EmbeddingModel: embeddingModel,
				})
				return err
			}
		} else {
			if err := clearRunID(); err != nil {
				_ = s.updateRepoMetadata(ctx, graph, req.ArtifactRef, repoEnrichmentUpdate{
					Mode:           mode,
					Status:         core.EnrichmentStatusFailed,
					Error:          err,
					StartedAt:      enrichmentStart,
					EndedAt:        time.Now().UTC(),
					EmbeddingModel: embeddingModel,
				})
				return err
			}
		}
	case core.EnrichmentModeFull:
		if err := s.updateRepoMetadata(ctx, graph, req.ArtifactRef, repoEnrichmentUpdate{
			Mode:           mode,
			Status:         core.EnrichmentStatusRunning,
			StartedAt:      enrichmentStart,
			EmbeddingModel: embeddingModel,
		}); err != nil {
			return err
		}
		blockIDs, packageIDs, projectIDs, err := resolveEnrichmentIDs(ctx, storage, repoRef, snapshot, batch, allowSnapshotFallback)
		if err != nil {
			return err
		}
		progressReporter := newIngestProgressReporter(state, enrichmentProgressStart, enrichmentProgressSpan, core.ProgressPhaseEnrichment)
		model, report, err := s.runFullEnrichment(ctx, graph, req, blockIDs, packageIDs, projectIDs, progressReporter)
		if err != nil {
			_ = s.updateRepoMetadata(ctx, graph, req.ArtifactRef, repoEnrichmentUpdate{
				Mode:           mode,
				Status:         core.EnrichmentStatusFailed,
				Error:          err,
				StartedAt:      enrichmentStart,
				EndedAt:        time.Now().UTC(),
				EmbeddingModel: embeddingModel,
			})
			return err
		}
		enrichmentModel = &model
		runTotals = &report.LatestRun
		runCalls = append([]core.LLMCallRecord(nil), report.Calls...)
		if updated, err := updateRepoIngestMetadata(ctx, storage, repoRef, repoIngestUpdate{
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
		} else {
			graph.setRepoMetadata(repoRef, updated, true)
		}
		if activateAfterIngest {
			activationNow := time.Now().UTC()
			if err := activateSnapshot(ctx, storage, graph.addr, s.logger, activation.ActivateRequest{
				ArtifactRef:   req.ArtifactRef,
				RunID:         req.RunID,
				VersionStart:  snapshot,
				TargetCommit:  commit,
				DefaultBranch: branch,
				Now:           activationNow,
			}); err != nil {
				_ = s.updateRepoMetadata(ctx, graph, req.ArtifactRef, repoEnrichmentUpdate{
					Mode:           mode,
					Status:         core.EnrichmentStatusFailed,
					Error:          err,
					StartedAt:      enrichmentStart,
					EndedAt:        time.Now().UTC(),
					EmbeddingModel: embeddingModel,
				})
				return err
			}
		} else {
			if err := clearRunID(); err != nil {
				_ = s.updateRepoMetadata(ctx, graph, req.ArtifactRef, repoEnrichmentUpdate{
					Mode:           mode,
					Status:         core.EnrichmentStatusFailed,
					Error:          err,
					StartedAt:      enrichmentStart,
					EndedAt:        time.Now().UTC(),
					EmbeddingModel: embeddingModel,
				})
				return err
			}
		}
	default:
		return fmt.Errorf("unknown enrichment_mode %q", mode)
	}

	state.Update(90, 100, "updating artifact metadata")
	if err := s.updateRepoMetadata(ctx, graph, req.ArtifactRef, repoEnrichmentUpdate{
		Mode:           mode,
		Model:          enrichmentModel,
		EmbeddingModel: embeddingModel,
		RunCostTotals:  runTotals,
		CallRecords:    runCalls,
		Status:         core.EnrichmentStatusComplete,
		StartedAt:      enrichmentStart,
		EndedAt:        time.Now().UTC(),
	}); err != nil {
		return err
	}
	s.logger.Info("ingest complete", appendRunCostLogFields([]any{
		"artifact_ref", repoRef.String(),
		"run_id", req.RunID,
		"commit", commit,
		"ingest_snapshot", plan.Snapshot,
		"module_version", versionInfo.ModuleVersion,
		"git_describe", versionInfo.GitDescribe,
		"latest_release", versionInfo.LatestRelease,
		"latest_tag", versionInfo.LatestTag,
	}, runTotals)...)
	state.Update(100, 100, "ingest complete")
	success = true
	return nil
}

// resolveEnrichmentMode validates enrichment_mode overrides.
func resolveEnrichmentMode(value string, _ core.Config) (string, error) {
	mode := strings.TrimSpace(value)
	if mode == "" {
		mode = core.EnrichmentModeFull
	}
	switch mode {
	case core.EnrichmentModeStructuralOnly, core.EnrichmentModeEmbeddingsOnly, core.EnrichmentModeFull:
		return mode, nil
	default:
		return "", fmt.Errorf("invalid enrichment_mode %q", mode)
	}
}

// shouldAllowSnapshotFallback reports whether enrichment should expand to snapshot-wide IDs when structural batches are empty.
func shouldAllowSnapshotFallback(plan structuralPlan, bootstrapApplied bool) bool {
	return plan.RunStructural && strings.TrimSpace(plan.FromRev) == "" && !bootstrapApplied
}

// runEmbeddingsOnly executes the embedding-only pipeline.
func (s *mcpServer) runEmbeddingsOnly(ctx context.Context, graph *graphTarget, req structural.Request, blockIDs, packageIDs, projectIDs []string, progress core.ProgressReporter) (core.LLMRunReport, error) {
	return runEmbeddingsOnlyWithSharedPostStructuralForCLI(ctx, graph.storage, graph.addr, s.logger, s.config, req, resolveEmbeddingModel(inspectOptions{}, s.config), blockIDs, packageIDs, projectIDs, progress)
}

// runFullEnrichment executes the full enrichment pipeline.
func (s *mcpServer) runFullEnrichment(ctx context.Context, graph *graphTarget, req structural.Request, blockIDs, packageIDs, projectIDs []string, progress core.ProgressReporter) (core.EnrichmentModel, core.LLMRunReport, error) {
	if strings.TrimSpace(graph.addr) == "" {
		return core.EnrichmentModel{}, core.LLMRunReport{}, fmt.Errorf("graph dgraph addr is empty")
	}
	factory := newProviderFactory(s.logger, s.config)
	summaryRef, err := resolveSummaryProviderRef(inspectOptions{}, s.config)
	if err != nil {
		return core.EnrichmentModel{}, core.LLMRunReport{}, err
	}
	embeddingRef, err := resolveEmbeddingProviderRef(s.config)
	if err != nil {
		return core.EnrichmentModel{}, core.LLMRunReport{}, err
	}
	summarizer, summaryMeta, err := factory.buildSummaryProvider(summaryRef)
	if err != nil {
		return core.EnrichmentModel{}, core.LLMRunReport{}, err
	}
	embedder, err := factory.buildEmbeddingProvider(embeddingRef)
	if err != nil {
		return core.EnrichmentModel{}, core.LLMRunReport{}, err
	}
	summaryModel := resolveSummaryModel(inspectOptions{}, s.config)
	embeddingModel := resolveEmbeddingModel(inspectOptions{}, s.config)

	ledgerClient, err := dgraphstore.Open(graph.addr)
	if err != nil {
		return core.EnrichmentModel{}, core.LLMRunReport{}, fmt.Errorf("ledger client: %w", err)
	}
	defer func() {
		_ = ledgerClient.Close()
	}()
	ledger, err := dgraphledger.NewLedger(ledgerClient)
	if err != nil {
		return core.EnrichmentModel{}, core.LLMRunReport{}, fmt.Errorf("ledger: %w", err)
	}
	templates, err := prompts.NewTemplateStore()
	if err != nil {
		return core.EnrichmentModel{}, core.LLMRunReport{}, fmt.Errorf("template store: %w", err)
	}
	service, err := enrichment.NewService(graph.storage, ledger, summarizer, embedder, templates, loadStructuredModelAllowlistFallback(s.logger), s.logger)
	if err != nil {
		return core.EnrichmentModel{}, core.LLMRunReport{}, fmt.Errorf("enrichment service: %w", err)
	}

	if err := service.CreateTasks(ctx, enrichment.CreateTasksRequest{
		ArtifactRef:  req.ArtifactRef,
		RunID:        req.RunID,
		VersionStart: req.Snapshot.Start,
		BlockIDs:     blockIDs,
		PackageIDs:   packageIDs,
		ProjectIDs:   projectIDs,
	}); err != nil {
		return core.EnrichmentModel{}, core.LLMRunReport{}, fmt.Errorf("create enrichment tasks: %w", err)
	}
	report, err := service.Run(ctx, enrichment.Request{
		ArtifactRef:             req.ArtifactRef,
		RunID:                   req.RunID,
		VersionStart:            req.Snapshot.Start,
		SummaryProvider:         summaryMeta.Provider,
		SummaryInterface:        summaryMeta.Interface,
		SummaryVersion:          s.config.Enrichment.Version,
		SummaryModel:            summaryModel,
		SummaryMaxTokens:        s.config.Enrichment.MaxTokens,
		SummaryTemperature:      s.config.Enrichment.Temperature,
		SummaryRetryMax:         s.config.Enrichment.RetryMax,
		SummaryBudgetCalls:      s.config.Enrichment.BudgetCalls,
		EmbeddingModel:          embeddingModel,
		EmbeddingDimensions:     s.config.Embedding.Dimensions,
		EmbeddingRetryMax:       s.config.Embedding.RetryMax,
		EmbeddingBudgetCalls:    s.config.Embedding.BudgetCalls,
		EmbeddingBudgetInputs:   s.config.Embedding.BudgetInputs,
		EmbeddingMaxInputTokens: s.config.Embedding.MaxInputTokens,
		EmbeddingChunkTokens:    s.config.Embedding.ChunkTokens,
		EmbeddingOversizePolicy: s.config.Embedding.OversizePolicy,
		Timeout:                 resolveTimeout(s.config),
		Progress:                progress,
	})
	if err != nil {
		return core.EnrichmentModel{}, report, err
	}
	return core.EnrichmentModel{
		Provider:    summaryMeta.Provider,
		Interface:   summaryMeta.Interface,
		Model:       summaryModel,
		Version:     s.config.Enrichment.Version,
		Temperature: s.config.Enrichment.Temperature,
	}, report, nil
}

// updateRepoMetadata writes enrichment availability for the repo.
func (s *mcpServer) updateRepoMetadata(ctx context.Context, graph *graphTarget, repoRef core.ArtifactRef, update repoEnrichmentUpdate) error {
	storage, err := graph.requireDgraphStorage()
	if err != nil {
		return err
	}
	metadata, err := updateRepoEnrichmentMetadata(ctx, storage, repoRef, update)
	if err != nil {
		return err
	}
	graph.setRepoMetadata(repoRef, metadata, true)
	return nil
}

// embedQueryText produces a single embedding for a text query.
func (s *mcpServer) embedQueryText(ctx context.Context, text string, overrideModel string) ([]float32, error) {
	factory := newProviderFactory(s.logger, s.config)
	embeddingRef, err := resolveEmbeddingProviderRef(s.config)
	if err != nil {
		return nil, err
	}
	embedder, err := factory.buildEmbeddingProvider(embeddingRef)
	if err != nil {
		return nil, err
	}
	model := strings.TrimSpace(overrideModel)
	if model == "" {
		model = resolveEmbeddingModel(inspectOptions{}, s.config)
	}
	if model == "" {
		return nil, fmt.Errorf("embedding model is empty")
	}
	result, err := embedder.Embed(ctx, core.EmbeddingRequest{
		Model:      model,
		Inputs:     []string{text},
		Dimensions: s.config.Embedding.Dimensions,
		Timeout:    s.config.Embedding.Timeout,
		RetryMax:   s.config.Embedding.RetryMax,
	})
	if err != nil {
		return nil, err
	}
	if len(result.Vectors) == 0 {
		return nil, fmt.Errorf("embedding provider returned no vectors")
	}
	return result.Vectors[0], nil
}
