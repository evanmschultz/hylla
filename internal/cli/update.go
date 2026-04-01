// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"os"
	"sort"
	"strings"
	"time"

	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	updatepkg "github.com/evanmschultz/hylla/internal/update"
)

const (
	// updateActionNoOp reports a lineage that does not need any new work.
	updateActionNoOp = updatepkg.ActionNoOp
	// updateActionConfirmRequired reports a legacy lineage that needs explicit policy confirmation.
	updateActionConfirmRequired = updatepkg.ActionConfirmRequired
	// updateActionBlocked reports a lineage whose next target is unsafe or divergent.
	updateActionBlocked = updatepkg.ActionBlocked
)

var (
	// resolveRepoSourceForUpdate resolves a source checkout for update planning and is overrideable in tests.
	resolveRepoSourceForUpdate = resolveRepoSource
	// latestGitHubReleaseForUpdate resolves the latest published GitHub release for stable-release planning and is overrideable in tests.
	latestGitHubReleaseForUpdate = latestGitHubRelease
	// gitLatestStableSemverTagForUpdate resolves the latest stable semver tag for update planning and is overrideable in tests.
	gitLatestStableSemverTagForUpdate = gitLatestStableSemverTagForRepoID
	// resolveUpdateTargetCommitForUpdate resolves the concrete commit for one planned update target and is overrideable in tests.
	resolveUpdateTargetCommitForUpdate = resolveUpdateTargetCommit
	// runInspectWithOptionsForUpdate executes a planned update through the inspect pipeline and is overrideable in tests.
	runInspectWithOptionsForUpdate = func(r *Runner, ctx context.Context, options inspectOptions) error {
		return r.runInspectWithOptions(ctx, options)
	}
)

// updateOptions captures CLI flags for the top-level update command.
type updateOptions struct {
	All                       bool   // All selects every ingested lineage in the chosen graph.
	ArtifactRef               string // ArtifactRef narrows the command to one artifact lineage.
	Branch                    string // Branch overrides the selected artifact branch when not encoded in artifact_ref.
	SourceDir                 string // SourceDir points at one local checkout used for local-vs-remote update selection.
	SourceChoice              string // SourceChoice forces auto|remote|local when SourceDir is available.
	DryRun                    bool   // DryRun previews update actions without executing them.
	Mode                      string // Mode filters lineages by stored/inferred update mode.
	GraphRef                  string // GraphRef selects one named graph.
	DgraphAddr                string // DgraphAddr overrides the target Dgraph address.
	OnlyOutdated              bool   // OnlyOutdated keeps only actionable rows in the final plan.
	SuppressCompletionSummary bool   // SuppressCompletionSummary disables per-lineage non-TUI inspect summaries during update execution.
}

// updatePolicyShowOptions captures CLI flags for update-policy show.
type updatePolicyShowOptions struct {
	ArtifactRef string // ArtifactRef identifies the target lineage.
	Branch      string // Branch overrides the artifact branch when needed.
	GraphRef    string // GraphRef selects one named graph.
	DgraphAddr  string // DgraphAddr overrides the target Dgraph address.
}

// updatePolicySetOptions captures CLI flags for update-policy set.
type updatePolicySetOptions struct {
	ArtifactRef     string // ArtifactRef identifies the target lineage.
	Branch          string // Branch overrides the artifact branch when needed.
	Mode            string // Mode sets stable_release|floating_branch|pinned.
	SelectorKind    string // SelectorKind sets release|version_tag|prerelease_tag|branch_head|commit.
	SelectorValue   string // SelectorValue records the explicit selector payload.
	TrackedBranch   string // TrackedBranch records the tracked branch for floating updates.
	AllowPrerelease string // AllowPrerelease optionally sets true|false.
	GraphRef        string // GraphRef selects one named graph.
	DgraphAddr      string // DgraphAddr overrides the target Dgraph address.
}

// artifactUpdatePlan captures one candidate lineage plus its dry-run result.
type artifactUpdatePlan = updatepkg.LineagePlan

// runUpdate executes the top-level update command.
func (r *Runner) runUpdate(ctx context.Context, args []string) error {
	options, err := parseUpdateArgs(args)
	if err != nil {
		return err
	}
	options.SuppressCompletionSummary = true
	entry := inspectRuntimeRegistryInstance{
		ID:        externalUpdateProcessID(),
		PID:       os.Getpid(),
		Kind:      "update",
		Title:     externalUpdateTitle(options),
		Status:    "running",
		StartedAt: time.Now().UTC(),
	}
	return runWithExternalInspectRuntime(ctx, r.logger, r.config, entry, func(processLogger ports.Logger) error {
		runner := NewRunner(processLogger, r.storage, r.config, r.schema, r.options)
		return runner.runUpdateWithOptions(ctx, options)
	})
}

// runUpdateWithOptions executes the top-level update command with already parsed options.
func (r *Runner) runUpdateWithOptions(ctx context.Context, options updateOptions) error {
	storage, err := r.resolveUpdateStorage(options.GraphRef, options.DgraphAddr)
	if err != nil {
		return err
	}
	service, err := r.newUpdateService(storage)
	if err != nil {
		return err
	}
	if options.All {
		groupPlans, err := service.PlanAllGroups(ctx, updatepkg.PlanFilter{
			Mode:         strings.TrimSpace(options.Mode),
			OnlyOutdated: options.OnlyOutdated,
		})
		if err != nil {
			return err
		}
		printRepoBranchUpdatePlans(groupPlans, options.DryRun)
		if options.DryRun {
			return nil
		}
		executablePlans := make([]artifactUpdatePlan, 0)
		manualIntervention := false
		for _, groupPlan := range groupPlans {
			for _, lineage := range groupPlan.Lineages {
				if !lineage.ActionClass.Actionable() || lineage.Err != nil || lineage.Policy == nil {
					switch lineage.ActionClass {
					case updateActionConfirmRequired, updateActionBlocked:
						manualIntervention = true
					}
					continue
				}
				executablePlans = append(executablePlans, lineage)
			}
		}
		executed, err := executeArtifactUpdatePlans(ctx, executablePlans, func(execCtx context.Context, plan artifactUpdatePlan) error {
			return r.executeArtifactUpdatePlan(execCtx, options, plan)
		})
		if err != nil {
			return err
		}
		if executed == 0 && manualIntervention {
			return fmt.Errorf("no selected repo groups were actionable; review the update plan output")
		}
		return renderUpdateCompletionSummary(executed)
	}
	plans, err := r.planArtifactUpdates(ctx, service, storage, options)
	if err != nil {
		return err
	}
	preparedPlans, err := prepareArtifactUpdatePlans(ctx, plans, updateSourceSelectionOptions{
		LocalSourceDir: strings.TrimSpace(options.SourceDir),
		Choice:         updateSourceChoice(strings.TrimSpace(options.SourceChoice)),
		Explicit:       strings.TrimSpace(options.SourceDir) != "",
	})
	if err != nil {
		return err
	}
	printPreparedArtifactUpdatePlans(preparedPlans, options.DryRun)
	if options.DryRun {
		return nil
	}
	executablePlans := make([]preparedArtifactUpdatePlan, 0, len(preparedPlans))
	for _, plan := range preparedPlans {
		if !plan.Plan.ActionClass.Actionable() || plan.Plan.Err != nil || plan.Plan.Policy == nil {
			continue
		}
		executablePlans = append(executablePlans, plan)
	}
	executed, err := executePreparedArtifactUpdatePlans(ctx, executablePlans, func(execCtx context.Context, plan preparedArtifactUpdatePlan) error {
		return r.executePreparedArtifactUpdatePlan(execCtx, options, plan)
	})
	if err != nil {
		return err
	}
	if executed == 0 && preparedUpdatePlansNeedManualIntervention(preparedPlans) {
		return fmt.Errorf("no selected lineages were actionable; review the update plan output")
	}
	return renderUpdateCompletionSummary(executed)
}

// runUpdatePolicyShow prints the stored or inferred policy for one lineage.
func (r *Runner) runUpdatePolicyShow(ctx context.Context, args []string) error {
	options, err := parseUpdatePolicyShowArgs(args)
	if err != nil {
		return err
	}
	storage, err := r.resolveUpdateStorage(options.GraphRef, options.DgraphAddr)
	if err != nil {
		return err
	}
	ref, err := resolveUpdateArtifactRef(ctx, storage, options.ArtifactRef, options.Branch, r.logger)
	if err != nil {
		return err
	}
	metadata, ok, err := storage.LoadArtifactMetadata(ctx, ref)
	if err != nil {
		return err
	}
	if !ok {
		return fmt.Errorf("artifact metadata missing for %s", ref.String())
	}
	resolution := resolveStoredOrInferredUpdatePolicy(metadata)
	payload := map[string]any{
		"artifact_ref":        ref.String(),
		"stored":              resolution.Stored,
		"confirm_required":    resolution.ConfirmRequired,
		"confirmation_reason": strings.TrimSpace(resolution.ConfirmationReason),
		"update_policy":       resolution.Policy,
	}
	return writeJSONOutput(payload)
}

// runUpdatePolicySet persists one explicit update policy override for a lineage.
func (r *Runner) runUpdatePolicySet(ctx context.Context, args []string) error {
	options, err := parseUpdatePolicySetArgs(args)
	if err != nil {
		return err
	}
	storage, err := r.resolveUpdateStorage(options.GraphRef, options.DgraphAddr)
	if err != nil {
		return err
	}
	ref, err := resolveUpdateArtifactRef(ctx, storage, options.ArtifactRef, options.Branch, r.logger)
	if err != nil {
		return err
	}
	metadata, ok, err := storage.LoadArtifactMetadata(ctx, ref)
	if err != nil {
		return err
	}
	if !ok {
		return fmt.Errorf("artifact metadata missing for %s", ref.String())
	}
	resolution := resolveStoredOrInferredUpdatePolicy(metadata)
	policy := baseUpdatePolicyForSet(metadata, resolution)
	if err := applyUpdatePolicySetOptions(policy, metadata, options); err != nil {
		return err
	}
	metadata.UpdatePolicy = policy.Clone()
	if err := storage.UpsertArtifactMetadata(ctx, metadata); err != nil {
		return err
	}
	return writeJSONOutput(map[string]any{
		"artifact_ref":  ref.String(),
		"update_policy": metadata.UpdatePolicy,
	})
}

// parseUpdateArgs parses flags for the top-level update command.
func parseUpdateArgs(args []string) (updateOptions, error) {
	var options updateOptions
	fs := flag.NewFlagSet("update", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.BoolVar(&options.All, "all", false, "Update every ingested lineage in the selected graph")
	fs.StringVar(&options.ArtifactRef, "artifact-ref", "", "Update one artifact lineage (artifact_id[@branch])")
	fs.StringVar(&options.Branch, "branch", "", "Override the artifact branch when --artifact-ref omits it")
	fs.StringVar(&options.SourceDir, "source-dir", "", "Compare one local checkout against the tracked remote target before updating")
	fs.StringVar(&options.SourceChoice, "source-choice", "", "Select auto|remote|local when --source-dir is provided")
	fs.BoolVar(&options.DryRun, "dry-run", false, "Preview update actions without executing them")
	fs.StringVar(&options.Mode, "mode", "", "Filter by stable_release|floating_branch|pinned")
	fs.StringVar(&options.GraphRef, "graph", "", "Select a graph registry key (dgraph only)")
	fs.StringVar(&options.DgraphAddr, "dgraph-addr", "", "Dgraph gRPC address override")
	fs.BoolVar(&options.OnlyOutdated, "only-outdated", false, "Hide rows that do not require new work")
	if err := fs.Parse(args); err != nil {
		return updateOptions{}, err
	}
	if len(fs.Args()) > 0 {
		return updateOptions{}, fmt.Errorf("unexpected arguments: %s", strings.Join(fs.Args(), " "))
	}
	if options.All && strings.TrimSpace(options.ArtifactRef) != "" {
		return updateOptions{}, fmt.Errorf("use either --all or --artifact-ref, not both")
	}
	if !options.All && strings.TrimSpace(options.ArtifactRef) == "" {
		return updateOptions{}, fmt.Errorf("use --all or provide --artifact-ref")
	}
	if options.All && strings.TrimSpace(options.SourceDir) != "" {
		return updateOptions{}, fmt.Errorf("--source-dir requires --artifact-ref because local-vs-remote choice is resolved per lineage")
	}
	if strings.TrimSpace(options.SourceChoice) != "" && strings.TrimSpace(options.SourceDir) == "" {
		return updateOptions{}, fmt.Errorf("--source-choice requires --source-dir")
	}
	if _, err := parseUpdateSourceChoice(options.SourceChoice); err != nil {
		return updateOptions{}, err
	}
	if mode := strings.TrimSpace(options.Mode); mode != "" {
		switch core.ArtifactUpdateMode(mode) {
		case core.ArtifactUpdateModeStableRelease, core.ArtifactUpdateModeFloatingBranch, core.ArtifactUpdateModePinned:
		default:
			return updateOptions{}, fmt.Errorf("update mode %q is invalid", mode)
		}
	}
	return options, nil
}

// parseUpdatePolicyShowArgs parses flags for update-policy show.
func parseUpdatePolicyShowArgs(args []string) (updatePolicyShowOptions, error) {
	var options updatePolicyShowOptions
	fs := flag.NewFlagSet("update-policy show", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.StringVar(&options.ArtifactRef, "artifact-ref", "", "Show policy for artifact_id[@branch]")
	fs.StringVar(&options.Branch, "branch", "", "Override the artifact branch when --artifact-ref omits it")
	fs.StringVar(&options.GraphRef, "graph", "", "Select a graph registry key (dgraph only)")
	fs.StringVar(&options.DgraphAddr, "dgraph-addr", "", "Dgraph gRPC address override")
	if err := fs.Parse(args); err != nil {
		return updatePolicyShowOptions{}, err
	}
	if len(fs.Args()) > 0 {
		return updatePolicyShowOptions{}, fmt.Errorf("unexpected arguments: %s", strings.Join(fs.Args(), " "))
	}
	if strings.TrimSpace(options.ArtifactRef) == "" {
		return updatePolicyShowOptions{}, fmt.Errorf("artifact-ref is required")
	}
	return options, nil
}

// parseUpdatePolicySetArgs parses flags for update-policy set.
func parseUpdatePolicySetArgs(args []string) (updatePolicySetOptions, error) {
	var options updatePolicySetOptions
	fs := flag.NewFlagSet("update-policy set", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.StringVar(&options.ArtifactRef, "artifact-ref", "", "Set policy for artifact_id[@branch]")
	fs.StringVar(&options.Branch, "branch", "", "Override the artifact branch when --artifact-ref omits it")
	fs.StringVar(&options.Mode, "mode", "", "Set stable_release|floating_branch|pinned")
	fs.StringVar(&options.SelectorKind, "selector-kind", "", "Set release|version_tag|prerelease_tag|branch_head|commit")
	fs.StringVar(&options.SelectorValue, "selector-value", "", "Record the explicit selector payload")
	fs.StringVar(&options.TrackedBranch, "tracked-branch", "", "Set the tracked branch for floating updates")
	fs.StringVar(&options.AllowPrerelease, "allow-prerelease", "", "Set true|false when prerelease tracking is allowed")
	fs.StringVar(&options.GraphRef, "graph", "", "Select a graph registry key (dgraph only)")
	fs.StringVar(&options.DgraphAddr, "dgraph-addr", "", "Dgraph gRPC address override")
	if err := fs.Parse(args); err != nil {
		return updatePolicySetOptions{}, err
	}
	if len(fs.Args()) > 0 {
		return updatePolicySetOptions{}, fmt.Errorf("unexpected arguments: %s", strings.Join(fs.Args(), " "))
	}
	if strings.TrimSpace(options.ArtifactRef) == "" {
		return updatePolicySetOptions{}, fmt.Errorf("artifact-ref is required")
	}
	if strings.TrimSpace(options.Mode) == "" && strings.TrimSpace(options.SelectorKind) == "" &&
		strings.TrimSpace(options.SelectorValue) == "" && strings.TrimSpace(options.TrackedBranch) == "" &&
		strings.TrimSpace(options.AllowPrerelease) == "" {
		return updatePolicySetOptions{}, fmt.Errorf("at least one update-policy field must be provided")
	}
	return options, nil
}

// resolveUpdateStorage resolves the storage target for update and update-policy commands.
func (r *Runner) resolveUpdateStorage(graphRef string, dgraphAddr string) (ports.StoragePort, error) {
	if r == nil {
		return nil, fmt.Errorf("runner is nil")
	}
	addr, err := resolveUpdateTargetAddr(r.config, graphRef, dgraphAddr)
	if err != nil {
		return nil, err
	}
	if strings.TrimSpace(addr) == strings.TrimSpace(r.config.Dgraph.Addr) && r.storage != nil {
		return r.storage, nil
	}
	return dgraphstore.NewStorage(addr, r.schema)
}

// newUpdateService constructs one backend update service from runner dependencies.
func (r *Runner) newUpdateService(storage ports.StoragePort) (*updatepkg.Service, error) {
	return updatepkg.NewService(updatepkg.ServiceDependencies{
		Storage:  storage,
		TempBase: resolveIngestTempBase(r.config),
		ResolveSource: func(req updatepkg.SourceRequest) (updatepkg.Source, error) {
			source, err := resolveRepoSourceForUpdate(repoSourceOptions{
				SourceDir: req.SourceDir,
				SourceURL: req.SourceURL,
				RunID:     req.RunID,
				TempDir:   req.TempDir,
				Ctx:       req.Ctx,
			})
			if err != nil {
				return updatepkg.Source{}, err
			}
			return updatepkg.Source{
				RepoRoot:   source.RepoRoot,
				SourceURL:  source.SourceURL,
				SourceID:   source.SourceID,
				ArtifactID: source.ArtifactID,
				Owner:      source.Owner,
				Name:       source.Name,
				Cleanup:    source.Cleanup,
			}, nil
		},
		LatestRelease:       latestGitHubReleaseForUpdate,
		LatestStableTag:     gitLatestStableSemverTagForUpdate,
		ResolveTargetCommit: resolveUpdateTargetCommitForUpdate,
	})
}

// resolveUpdateTargetAddr resolves the selected Dgraph address for update commands.
func resolveUpdateTargetAddr(config core.Config, graphRef string, dgraphAddr string) (string, error) {
	graphRef = strings.TrimSpace(graphRef)
	dgraphAddr = strings.TrimSpace(dgraphAddr)
	if graphRef != "" && dgraphAddr != "" {
		return "", fmt.Errorf("use either --graph or --dgraph-addr, not both")
	}
	if graphRef != "" {
		return resolveGraphDgraphAddr(config, graphRef)
	}
	if dgraphAddr != "" {
		return dgraphAddr, nil
	}
	addr := strings.TrimSpace(config.Dgraph.Addr)
	if addr == "" {
		return "", fmt.Errorf("dgraph address is empty")
	}
	return addr, nil
}

// resolveUpdateArtifactRef resolves one artifact_ref plus branch override to one stored lineage key.
func resolveUpdateArtifactRef(ctx context.Context, storage ports.StoragePort, artifactRefValue string, branch string, logger ports.Logger) (core.ArtifactRef, error) {
	ref, err := parseArtifactRef(artifactRefValue)
	if err != nil {
		return core.ArtifactRef{}, err
	}
	branch = strings.TrimSpace(branch)
	if branch != "" {
		if strings.TrimSpace(ref.Branch) != "" && strings.TrimSpace(ref.Branch) != branch {
			return core.ArtifactRef{}, fmt.Errorf("artifact_ref branch %q conflicts with --branch %q", ref.Branch, branch)
		}
		ref.Branch = branch
	}
	if strings.TrimSpace(ref.Branch) != "" {
		return ref, nil
	}
	if storage != nil {
		if _, ok, err := storage.LoadArtifactMetadata(ctx, ref); err != nil {
			return core.ArtifactRef{}, err
		} else if ok {
			return ref, nil
		}
	}
	resolvedBranch, err := resolveArtifactBranch(ctx, storage, ref.ArtifactID, "", "", logger)
	if err != nil {
		return core.ArtifactRef{}, err
	}
	ref.Branch = strings.TrimSpace(resolvedBranch)
	return ref, nil
}

// planArtifactUpdates builds dry-run plans for every explicitly selected lineage.
func (r *Runner) planArtifactUpdates(ctx context.Context, service *updatepkg.Service, storage ports.StoragePort, options updateOptions) ([]artifactUpdatePlan, error) {
	refs := make([]core.ArtifactRef, 0, 1)
	ref, err := resolveUpdateArtifactRef(ctx, storage, options.ArtifactRef, options.Branch, r.logger)
	if err != nil {
		return nil, err
	}
	refs = append(refs, ref)
	plans := make([]artifactUpdatePlan, 0, len(refs))
	for _, ref := range refs {
		metadata, ok, err := storage.LoadArtifactMetadata(ctx, ref)
		if err != nil {
			return nil, err
		}
		if !ok {
			continue
		}
		plan := service.PlanMetadata(ctx, metadata)
		if !matchesUpdateModeFilter(plan, options.Mode) {
			continue
		}
		if options.OnlyOutdated && !plan.ActionClass.Actionable() {
			continue
		}
		plans = append(plans, plan)
	}
	sort.Slice(plans, func(left int, right int) bool {
		if plans[left].ArtifactRefString() != plans[right].ArtifactRefString() {
			return plans[left].ArtifactRefString() < plans[right].ArtifactRefString()
		}
		return plans[left].TargetCommit < plans[right].TargetCommit
	})
	return plans, nil
}

// prepareArtifactUpdatePlans applies optional local-vs-remote source-choice handling to a set of lineage plans.
func prepareArtifactUpdatePlans(ctx context.Context, plans []artifactUpdatePlan, options updateSourceSelectionOptions) ([]preparedArtifactUpdatePlan, error) {
	prepared := make([]preparedArtifactUpdatePlan, 0, len(plans))
	for _, plan := range plans {
		item, err := prepareArtifactUpdatePlanWithSource(ctx, plan, options)
		if err != nil {
			return nil, err
		}
		prepared = append(prepared, item)
	}
	return prepared, nil
}

// matchesUpdateModeFilter reports whether the plan matches the requested mode filter.
func matchesUpdateModeFilter(plan artifactUpdatePlan, mode string) bool {
	mode = strings.TrimSpace(mode)
	if mode == "" {
		return true
	}
	return strings.EqualFold(plan.ModeString(), mode)
}

// resolveUpdateTargetCommit resolves the concrete commit hash for one update ref.
func resolveUpdateTargetCommit(ctx context.Context, repoRoot string, requestedRef string) (string, error) {
	requestedRef = strings.TrimSpace(requestedRef)
	if requestedRef == "" {
		return "", fmt.Errorf("requested ref is empty")
	}
	commit, err := runGit(ctx, repoRoot, "rev-parse", requestedRef+"^{commit}")
	if err != nil {
		return "", err
	}
	return strings.TrimSpace(commit), nil
}

// executeArtifactUpdatePlan executes one actionable lineage update through the existing inspect pipeline.
func (r *Runner) executeArtifactUpdatePlan(ctx context.Context, options updateOptions, plan artifactUpdatePlan) error {
	if !plan.ActionClass.Actionable() {
		return nil
	}
	inspectOptions := inspectOptions{
		SourceURL:                 plan.Metadata.SourceURL,
		ArtifactID:                plan.Metadata.ArtifactRef.ArtifactID,
		Branch:                    plan.Metadata.ArtifactRef.Branch,
		Interactive:               false,
		EnrichmentMode:            strings.TrimSpace(plan.EnrichmentMode),
		GraphRef:                  strings.TrimSpace(options.GraphRef),
		DgraphAddr:                strings.TrimSpace(options.DgraphAddr),
		RunID:                     updateInspectRunID(plan),
		SuppressCompletionSummary: options.SuppressCompletionSummary,
	}
	if plan.Policy != nil && plan.Policy.Mode == core.ArtifactUpdateModeFloatingBranch {
		if requestedBranch := strings.TrimSpace(plan.RequestedRef); requestedBranch != "" {
			inspectOptions.Branch = requestedBranch
		}
	} else {
		inspectOptions.Ref = plan.RequestedRef
	}
	return runInspectWithOptionsForUpdate(r, ctx, inspectOptions)
}

// executePreparedArtifactUpdatePlan executes one prepared lineage update through the existing inspect pipeline.
func (r *Runner) executePreparedArtifactUpdatePlan(ctx context.Context, options updateOptions, prepared preparedArtifactUpdatePlan) error {
	if !prepared.Plan.ActionClass.Actionable() {
		return nil
	}
	if prepared.Source.Choice == updateSourceChoiceLocal {
		inspectOptions := inspectOptions{
			SourceDir:                 strings.TrimSpace(prepared.Source.LocalRepoRoot),
			ArtifactID:                prepared.Plan.Metadata.ArtifactRef.ArtifactID,
			Branch:                    prepared.Plan.Metadata.ArtifactRef.Branch,
			Commit:                    strings.TrimSpace(prepared.Source.LocalCommit),
			Interactive:               false,
			EnrichmentMode:            strings.TrimSpace(prepared.Plan.EnrichmentMode),
			GraphRef:                  strings.TrimSpace(options.GraphRef),
			DgraphAddr:                strings.TrimSpace(options.DgraphAddr),
			RunID:                     updateInspectRunID(prepared.Plan),
			SuppressCompletionSummary: options.SuppressCompletionSummary,
		}
		return runInspectWithOptionsForUpdate(r, ctx, inspectOptions)
	}
	return r.executeArtifactUpdatePlan(ctx, options, prepared.Plan)
}

// updateInspectRunID derives one unique inspect run id for one artifact update execution.
func updateInspectRunID(plan artifactUpdatePlan) string {
	baseRunID := fmt.Sprintf("inspect-update-%d", time.Now().UTC().UnixNano())
	suffix := sanitizeInspectRunIDSegment(plan.ArtifactRefString())
	if suffix == "" {
		return baseRunID
	}
	return baseRunID + "-" + suffix
}

// printArtifactUpdatePlans renders one concise dry-run summary to stdout.
func printArtifactUpdatePlans(plans []artifactUpdatePlan, dryRun bool) {
	if len(plans) == 0 {
		if dryRun {
			_, _ = fmt.Fprintln(os.Stdout, "No matching lineages for update dry-run.")
		} else {
			_, _ = fmt.Fprintln(os.Stdout, "No matching lineages to update.")
		}
		return
	}
	header := "Update plan"
	if dryRun {
		header = "Update dry-run"
	}
	_, _ = fmt.Fprintf(os.Stdout, "%s (%d lineages)\n", header, len(plans))
	for _, plan := range plans {
		mode := plan.ModeString()
		if mode == "" {
			mode = "unknown"
		}
		line := fmt.Sprintf("- %s  mode=%s  action=%s", plan.ArtifactRefString(), mode, plan.ActionClass)
		if strings.TrimSpace(plan.RequestedRef) != "" {
			line += fmt.Sprintf("  ref=%s", plan.RequestedRef)
		}
		if strings.TrimSpace(plan.TargetCommit) != "" {
			line += fmt.Sprintf("  commit=%s", shortHash(plan.TargetCommit))
		}
		_, _ = fmt.Fprintln(os.Stdout, line)
		reason := strings.TrimSpace(plan.Reason)
		if reason != "" {
			_, _ = fmt.Fprintf(os.Stdout, "  %s\n", reason)
		}
		if plan.Err != nil {
			_, _ = fmt.Fprintf(os.Stdout, "  error: %s\n", plan.Err)
		}
	}
}

// printPreparedArtifactUpdatePlans renders one concise dry-run summary with any source-choice details applied.
func printPreparedArtifactUpdatePlans(plans []preparedArtifactUpdatePlan, dryRun bool) {
	if len(plans) == 0 {
		if dryRun {
			_, _ = fmt.Fprintln(os.Stdout, "No matching lineages for update dry-run.")
		} else {
			_, _ = fmt.Fprintln(os.Stdout, "No matching lineages to update.")
		}
		return
	}
	header := "Update plan"
	if dryRun {
		header = "Update dry-run"
	}
	_, _ = fmt.Fprintf(os.Stdout, "%s (%d lineages)\n", header, len(plans))
	for _, prepared := range plans {
		plan := prepared.Plan
		mode := plan.ModeString()
		if mode == "" {
			mode = "unknown"
		}
		line := fmt.Sprintf("- %s  mode=%s  action=%s", plan.ArtifactRefString(), mode, plan.ActionClass)
		if strings.TrimSpace(plan.RequestedRef) != "" {
			line += fmt.Sprintf("  ref=%s", plan.RequestedRef)
		}
		if strings.TrimSpace(plan.TargetCommit) != "" {
			line += fmt.Sprintf("  commit=%s", shortHash(plan.TargetCommit))
		}
		_, _ = fmt.Fprintln(os.Stdout, line)
		if reason := strings.TrimSpace(plan.Reason); reason != "" {
			_, _ = fmt.Fprintf(os.Stdout, "  %s\n", reason)
		}
		if sourceLine := renderPreparedUpdateSourceSummary(prepared.Source); sourceLine != "" {
			_, _ = fmt.Fprintf(os.Stdout, "  %s\n", sourceLine)
		}
		if plan.Err != nil {
			_, _ = fmt.Fprintf(os.Stdout, "  error: %s\n", plan.Err)
		}
	}
}

// renderPreparedUpdateSourceSummary renders one concise source-choice status line.
func renderPreparedUpdateSourceSummary(selection updateSourceSelection) string {
	if strings.TrimSpace(selection.LocalSourceDir) == "" {
		return ""
	}
	parts := []string{"source=" + string(selection.Choice)}
	if selection.ChoiceRequired {
		parts = []string{"source=choice-required"}
	}
	if selection.Relation != updateSourceRelationUnknown {
		parts = append(parts, "relation="+string(selection.Relation))
	}
	if selection.LocalAhead > 0 {
		parts = append(parts, fmt.Sprintf("local_ahead=%d", selection.LocalAhead))
	}
	if selection.RemoteAhead > 0 {
		parts = append(parts, fmt.Sprintf("remote_ahead=%d", selection.RemoteAhead))
	}
	if localCommit := shortHash(strings.TrimSpace(selection.LocalCommit)); localCommit != "" {
		parts = append(parts, "local_commit="+localCommit)
	}
	if remoteCommit := shortHash(strings.TrimSpace(selection.RemoteCommit)); remoteCommit != "" {
		parts = append(parts, "remote_commit="+remoteCommit)
	}
	return strings.Join(parts, "  ")
}

// printRepoBranchUpdatePlans renders grouped dry-run summaries for repo/branch-first discovery.
func printRepoBranchUpdatePlans(plans []updatepkg.RepoBranchPlan, dryRun bool) {
	if len(plans) == 0 {
		if dryRun {
			_, _ = fmt.Fprintln(os.Stdout, "No matching repo/branch groups for update dry-run.")
		} else {
			_, _ = fmt.Fprintln(os.Stdout, "No matching repo/branch groups to update.")
		}
		return
	}
	header := "Update plan"
	if dryRun {
		header = "Update dry-run"
	}
	_, _ = fmt.Fprintf(os.Stdout, "%s (%d repo/branch groups)\n", header, len(plans))
	for _, group := range plans {
		mode := strings.TrimSpace(group.Mode)
		if mode == "" {
			mode = "mixed"
		}
		line := fmt.Sprintf("- %s  mode=%s  action=%s", group.Display, mode, group.ActionClass)
		if strings.TrimSpace(group.RequestedRef) != "" {
			line += fmt.Sprintf("  ref=%s", group.RequestedRef)
		}
		if strings.TrimSpace(group.TargetCommit) != "" {
			line += fmt.Sprintf("  commit=%s", shortHash(group.TargetCommit))
		}
		_, _ = fmt.Fprintln(os.Stdout, line)
		if reason := strings.TrimSpace(group.Reason); reason != "" {
			_, _ = fmt.Fprintf(os.Stdout, "  %s\n", reason)
		}
		for _, lineage := range group.Lineages {
			mode := lineage.ModeString()
			if mode == "" {
				mode = "unknown"
			}
			line := fmt.Sprintf("  - %s  mode=%s  action=%s", lineage.ArtifactRefString(), mode, lineage.ActionClass)
			if strings.TrimSpace(lineage.RequestedRef) != "" {
				line += fmt.Sprintf("  ref=%s", lineage.RequestedRef)
			}
			if strings.TrimSpace(lineage.TargetCommit) != "" {
				line += fmt.Sprintf("  commit=%s", shortHash(lineage.TargetCommit))
			}
			_, _ = fmt.Fprintln(os.Stdout, line)
			if reason := strings.TrimSpace(lineage.Reason); reason != "" {
				_, _ = fmt.Fprintf(os.Stdout, "    %s\n", reason)
			}
			if lineage.Err != nil {
				_, _ = fmt.Fprintf(os.Stdout, "    error: %s\n", lineage.Err)
			}
		}
	}
}

// baseUpdatePolicyForSet builds the mutable base policy for update-policy set operations.
func baseUpdatePolicyForSet(metadata core.ArtifactMetadata, resolution updatePolicyResolution) *core.ArtifactUpdatePolicy {
	if resolution.Policy != nil {
		return resolution.Policy.Clone()
	}
	return &core.ArtifactUpdatePolicy{
		Mode:            core.ArtifactUpdateModeFloatingBranch,
		SelectorKind:    core.ArtifactUpdateSelectorKindBranchHead,
		SelectorValue:   metadata.ArtifactRef.Branch,
		TrackedBranch:   metadata.ArtifactRef.Branch,
		AllowPrerelease: false,
	}
}

// applyUpdatePolicySetOptions applies CLI overrides to one policy and validates the result.
func applyUpdatePolicySetOptions(policy *core.ArtifactUpdatePolicy, metadata core.ArtifactMetadata, options updatePolicySetOptions) error {
	if policy == nil {
		return fmt.Errorf("update policy is nil")
	}
	modeExplicit := strings.TrimSpace(options.Mode)
	if modeExplicit != "" {
		baseline, err := updatepkg.BuildUpdatePolicyForModeSelection(metadata, core.ArtifactUpdateMode(modeExplicit))
		if err != nil {
			return err
		}
		*policy = *baseline
	}
	if selectorKind := strings.TrimSpace(options.SelectorKind); selectorKind != "" {
		policy.SelectorKind = core.ArtifactUpdateSelectorKind(selectorKind)
	}
	if selectorValue := strings.TrimSpace(options.SelectorValue); selectorValue != "" {
		policy.SelectorValue = selectorValue
	}
	if trackedBranch := strings.TrimSpace(options.TrackedBranch); trackedBranch != "" {
		policy.TrackedBranch = trackedBranch
	}
	if allowPrerelease := strings.TrimSpace(options.AllowPrerelease); allowPrerelease != "" {
		parsed, err := parseBoolValue(allowPrerelease)
		if err != nil {
			return fmt.Errorf("allow-prerelease: %w", err)
		}
		policy.AllowPrerelease = parsed
	}
	if strings.TrimSpace(options.SelectorValue) == "" && (modeExplicit != "" || strings.TrimSpace(options.SelectorKind) != "" || strings.TrimSpace(options.TrackedBranch) != "") {
		policy.SelectorValue = ""
	}
	if policy.SelectorKind == "" {
		switch policy.Mode {
		case core.ArtifactUpdateModeStableRelease:
			policy.SelectorKind = core.ArtifactUpdateSelectorKindVersionTag
		case core.ArtifactUpdateModePinned:
			policy.SelectorKind = core.ArtifactUpdateSelectorKindCommit
		default:
			policy.SelectorKind = core.ArtifactUpdateSelectorKindBranchHead
		}
	}
	if policy.Mode == core.ArtifactUpdateModeFloatingBranch && strings.TrimSpace(policy.TrackedBranch) == "" {
		policy.TrackedBranch = strings.TrimSpace(metadata.ArtifactRef.Branch)
	}
	if strings.TrimSpace(policy.SelectorValue) == "" {
		switch policy.SelectorKind {
		case core.ArtifactUpdateSelectorKindRelease:
			policy.SelectorValue = strings.TrimSpace(metadata.LatestRelease)
		case core.ArtifactUpdateSelectorKindVersionTag, core.ArtifactUpdateSelectorKindPrereleaseTag:
			if exactTag, ok := updatepkg.ExactSemverTagFromDescribe(metadata.GitDescribe); ok {
				policy.SelectorValue = exactTag
			}
		case core.ArtifactUpdateSelectorKindBranchHead:
			policy.SelectorValue = strings.TrimSpace(policy.TrackedBranch)
		case core.ArtifactUpdateSelectorKindCommit:
			policy.SelectorValue = strings.TrimSpace(metadata.TargetCommit)
			if policy.SelectorValue == "" {
				policy.SelectorValue = strings.TrimSpace(metadata.LastStructuralCommit)
			}
		}
	}
	return policy.Validate()
}

// writeJSONOutput writes one indented JSON payload to stdout.
func writeJSONOutput(payload any) error {
	encoder := json.NewEncoder(os.Stdout)
	encoder.SetIndent("", "  ")
	return encoder.Encode(payload)
}

// updatePlansNeedManualIntervention reports whether the selected plans require explicit follow-up instead of a no-op success.
func updatePlansNeedManualIntervention(plans []artifactUpdatePlan) bool {
	for _, plan := range plans {
		if plan.Err != nil {
			return true
		}
		switch plan.ActionClass {
		case updateActionConfirmRequired, updateActionBlocked:
			return true
		}
	}
	return false
}

// preparedUpdatePlansNeedManualIntervention reports whether the selected prepared plans require explicit follow-up instead of a no-op success.
func preparedUpdatePlansNeedManualIntervention(plans []preparedArtifactUpdatePlan) bool {
	for _, plan := range plans {
		if plan.Plan.Err != nil {
			return true
		}
		switch plan.Plan.ActionClass {
		case updateActionConfirmRequired, updateActionBlocked:
			return true
		}
	}
	return false
}
