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
)

// updateActionClass labels the effective work an update plan would perform.
type updateActionClass string

const (
	// updateActionNoOp reports a lineage that does not need any new work.
	updateActionNoOp updateActionClass = "no-op"
	// updateActionMetadataRefresh reports a duplicate-commit lineage that only needs metadata refresh.
	updateActionMetadataRefresh updateActionClass = "metadata_refresh"
	// updateActionStructuralUpdate reports a lineage that needs structural ingest work.
	updateActionStructuralUpdate updateActionClass = "structural_update"
	// updateActionStructuralEnrichmentUpdate reports a lineage that needs structural plus full enrichment work.
	updateActionStructuralEnrichmentUpdate updateActionClass = "structural_enrichment_update"
	// updateActionConfirmRequired reports a legacy lineage that needs explicit policy confirmation.
	updateActionConfirmRequired updateActionClass = "confirm_required"
	// updateActionBlocked reports a lineage whose next target is unsafe or divergent.
	updateActionBlocked updateActionClass = "blocked"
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

// actionable reports whether the plan should execute work when not in dry-run mode.
func (c updateActionClass) actionable() bool {
	switch c {
	case updateActionMetadataRefresh, updateActionStructuralUpdate, updateActionStructuralEnrichmentUpdate:
		return true
	default:
		return false
	}
}

// updateOptions captures CLI flags for the top-level update command.
type updateOptions struct {
	All          bool   // All selects every ingested lineage in the chosen graph.
	ArtifactRef  string // ArtifactRef narrows the command to one artifact lineage.
	Branch       string // Branch overrides the selected artifact branch when not encoded in artifact_ref.
	DryRun       bool   // DryRun previews update actions without executing them.
	Mode         string // Mode filters lineages by stored/inferred update mode.
	GraphRef     string // GraphRef selects one named graph.
	DgraphAddr   string // DgraphAddr overrides the target Dgraph address.
	OnlyOutdated bool   // OnlyOutdated keeps only actionable rows in the final plan.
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
type artifactUpdatePlan struct {
	Metadata     core.ArtifactMetadata      // Metadata holds the stored lineage metadata row.
	Resolution   updatePolicyResolution     // Resolution captures the stored or inferred policy decision.
	Policy       *core.ArtifactUpdatePolicy // Policy is the effective policy used for planning when available.
	RequestedRef string                     // RequestedRef is the ref/tag/branch that the next update would request.
	TargetCommit string                     // TargetCommit is the resolved commit for the requested ref.
	ActionClass  updateActionClass          // ActionClass labels the expected work class.
	Reason       string                     // Reason explains why the plan selected this action.
	Enrich       bool                       // Enrich reports whether full enrichment would run during execution.
	Err          error                      // Err records an unsafe or failed planning result.
}

// artifactRefString returns the canonical artifact_ref for plan sorting and printing.
func (p artifactUpdatePlan) artifactRefString() string {
	return p.Metadata.ArtifactRef.String()
}

// modeString returns the effective policy mode when available.
func (p artifactUpdatePlan) modeString() string {
	if p.Policy == nil {
		return ""
	}
	return string(p.Policy.Mode)
}

// runUpdate executes the top-level update command.
func (r *Runner) runUpdate(ctx context.Context, args []string) error {
	options, err := parseUpdateArgs(args)
	if err != nil {
		return err
	}
	storage, err := r.resolveUpdateStorage(options.GraphRef, options.DgraphAddr)
	if err != nil {
		return err
	}
	plans, err := r.planArtifactUpdates(ctx, storage, options)
	if err != nil {
		return err
	}
	printArtifactUpdatePlans(plans, options.DryRun)
	if options.DryRun {
		return nil
	}
	executed := 0
	for _, plan := range plans {
		if !plan.ActionClass.actionable() || plan.Err != nil || plan.Policy == nil {
			continue
		}
		if err := r.executeArtifactUpdatePlan(ctx, options, plan); err != nil {
			return err
		}
		executed++
	}
	if executed == 0 && updatePlansNeedManualIntervention(plans) {
		return fmt.Errorf("no selected lineages were actionable; review the update plan output")
	}
	_, _ = fmt.Fprintf(os.Stdout, "\nExecuted %d update(s).\n", executed)
	return nil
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

// listAllArtifactMetadataRefs loads every stored artifact lineage key from metadata rows.
func listAllArtifactMetadataRefs(ctx context.Context, storage ports.StoragePort) ([]core.ArtifactRef, error) {
	if storage == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	raw, err := storage.Query(ctx, `{
  repos(func: type(artifact.Metadata)) {
    artifact_ref
    branch
  }
}`, nil)
	if err != nil {
		return nil, err
	}
	type row struct {
		ArtifactRef string `json:"artifact_ref"`
		Branch      string `json:"branch"`
	}
	var payload struct {
		Repos []row `json:"repos"`
		Data  struct {
			Repos []row `json:"repos"`
		} `json:"data"`
	}
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, fmt.Errorf("decode artifact metadata refs: %w", err)
	}
	rows := payload.Repos
	if len(rows) == 0 {
		rows = payload.Data.Repos
	}
	refs := make([]core.ArtifactRef, 0, len(rows))
	seen := map[string]struct{}{}
	for _, row := range rows {
		ref, err := parseArtifactRef(row.ArtifactRef)
		if err != nil {
			continue
		}
		if strings.TrimSpace(ref.Branch) == "" {
			ref.Branch = strings.TrimSpace(row.Branch)
		}
		key := ref.String()
		if key == "" {
			continue
		}
		if _, ok := seen[key]; ok {
			continue
		}
		seen[key] = struct{}{}
		refs = append(refs, ref)
	}
	sort.Slice(refs, func(left int, right int) bool {
		if refs[left].ArtifactID != refs[right].ArtifactID {
			return refs[left].ArtifactID < refs[right].ArtifactID
		}
		return refs[left].Branch < refs[right].Branch
	})
	return refs, nil
}

// planArtifactUpdates builds dry-run plans for every selected lineage.
func (r *Runner) planArtifactUpdates(ctx context.Context, storage ports.StoragePort, options updateOptions) ([]artifactUpdatePlan, error) {
	refs := make([]core.ArtifactRef, 0, 1)
	if options.All {
		allRefs, err := listAllArtifactMetadataRefs(ctx, storage)
		if err != nil {
			return nil, err
		}
		refs = append(refs, allRefs...)
	} else {
		ref, err := resolveUpdateArtifactRef(ctx, storage, options.ArtifactRef, options.Branch, r.logger)
		if err != nil {
			return nil, err
		}
		refs = append(refs, ref)
	}
	plans := make([]artifactUpdatePlan, 0, len(refs))
	tempBase := resolveIngestTempBase(r.config)
	for _, ref := range refs {
		metadata, ok, err := storage.LoadArtifactMetadata(ctx, ref)
		if err != nil {
			return nil, err
		}
		if !ok {
			continue
		}
		plan := buildArtifactUpdatePlan(ctx, tempBase, metadata)
		if !matchesUpdateModeFilter(plan, options.Mode) {
			continue
		}
		if options.OnlyOutdated && !plan.ActionClass.actionable() {
			continue
		}
		plans = append(plans, plan)
	}
	sort.Slice(plans, func(left int, right int) bool {
		if plans[left].artifactRefString() != plans[right].artifactRefString() {
			return plans[left].artifactRefString() < plans[right].artifactRefString()
		}
		return plans[left].TargetCommit < plans[right].TargetCommit
	})
	return plans, nil
}

// matchesUpdateModeFilter reports whether the plan matches the requested mode filter.
func matchesUpdateModeFilter(plan artifactUpdatePlan, mode string) bool {
	mode = strings.TrimSpace(mode)
	if mode == "" {
		return true
	}
	return strings.EqualFold(plan.modeString(), mode)
}

// buildArtifactUpdatePlan resolves one lineage into a dry-run update plan.
func buildArtifactUpdatePlan(ctx context.Context, tempBase string, metadata core.ArtifactMetadata) artifactUpdatePlan {
	resolution := resolveStoredOrInferredUpdatePolicy(metadata)
	plan := artifactUpdatePlan{
		Metadata:   metadata,
		Resolution: resolution,
		Policy:     resolution.Policy,
	}
	if resolution.ConfirmRequired {
		plan.ActionClass = updateActionConfirmRequired
		plan.Reason = strings.TrimSpace(resolution.ConfirmationReason)
		return plan
	}
	if plan.Policy == nil {
		plan.ActionClass = updateActionConfirmRequired
		plan.Reason = "update policy is missing"
		return plan
	}
	if plan.Policy.Mode == core.ArtifactUpdateModePinned {
		plan.ActionClass = updateActionNoOp
		plan.Reason = "pinned policy"
		return plan
	}
	source, err := resolveRepoSourceForUpdate(repoSourceOptions{
		SourceURL: metadata.SourceURL,
		RunID:     updatePlanningRunID(metadata.ArtifactRef),
		TempDir:   tempBase,
		Ctx:       ctx,
	})
	if err != nil {
		plan.ActionClass = updateActionBlocked
		plan.Err = err
		plan.Reason = err.Error()
		return plan
	}
	defer func() {
		if source.Cleanup != nil {
			_ = source.Cleanup(true)
		}
	}()
	requestedRef, reason, err := resolveRequestedRefForUpdate(ctx, source, metadata, *plan.Policy)
	if err != nil {
		plan.ActionClass = updateActionBlocked
		plan.Err = err
		plan.Reason = err.Error()
		return plan
	}
	plan.RequestedRef = requestedRef
	plan.Reason = reason
	if strings.TrimSpace(requestedRef) == "" {
		plan.ActionClass = updateActionNoOp
		if plan.Reason == "" {
			plan.Reason = "no newer target available"
		}
		return plan
	}
	targetCommit, err := resolveUpdateTargetCommitForUpdate(ctx, source.RepoRoot, requestedRef)
	if err != nil {
		plan.ActionClass = updateActionBlocked
		plan.Err = err
		plan.Reason = err.Error()
		return plan
	}
	plan.TargetCommit = targetCommit
	plan.Enrich = shouldUpdateWithFullEnrichment(metadata)
	mode := core.EnrichmentModeStructuralOnly
	if plan.Enrich {
		mode = core.EnrichmentModeFull
	}
	if _, ok := resumeSnapshotForIncompleteFullEnrichment(metadata, mode, targetCommit); ok {
		plan.ActionClass = updateActionStructuralEnrichmentUpdate
		plan.Reason = "resume incomplete full enrichment"
		return plan
	}
	if _, ok := duplicateCommitRefreshSnapshot(metadata, mode, targetCommit); ok {
		plan.ActionClass = updateActionMetadataRefresh
		plan.Reason = "refresh metadata for already satisfied commit"
		return plan
	}
	if err := ensureCommitNotInIngestLedger(mode, metadata.IngestSnapshotLedger, targetCommit); err != nil {
		plan.ActionClass = updateActionNoOp
		plan.Reason = err.Error()
		return plan
	}
	if err := ensureCommitMonotonic(ctx, source.RepoRoot, mode, lastCommitForMode(metadata, mode), targetCommit); err != nil {
		plan.ActionClass = updateActionBlocked
		plan.Err = err
		plan.Reason = err.Error()
		return plan
	}
	backfill, err := isBackfillCommit(ctx, source.RepoRoot, metadata.LastStructuralCommit, targetCommit)
	if err != nil {
		plan.ActionClass = updateActionBlocked
		plan.Err = err
		plan.Reason = err.Error()
		return plan
	}
	if plan.Enrich {
		plan.ActionClass = updateActionStructuralEnrichmentUpdate
		if backfill {
			plan.Reason = "structural backfill plus full enrichment"
		} else {
			plan.Reason = "structural update plus full enrichment"
		}
		return plan
	}
	plan.ActionClass = updateActionStructuralUpdate
	if backfill {
		plan.Reason = "structural backfill"
	} else {
		plan.Reason = "structural update"
	}
	return plan
}

// updatePlanningRunID builds one isolated temp clone run id for dry-run planning.
func updatePlanningRunID(ref core.ArtifactRef) string {
	artifactID := strings.NewReplacer("/", "-", "@", "-", ":", "-").Replace(strings.TrimSpace(ref.ArtifactID))
	branch := strings.NewReplacer("/", "-", "@", "-", ":", "-").Replace(strings.TrimSpace(ref.Branch))
	return fmt.Sprintf("update-plan-%s-%s-%d", artifactID, branch, time.Now().UTC().UnixNano())
}

// resolveRequestedRefForUpdate resolves the ref/tag/branch that update execution should request next.
func resolveRequestedRefForUpdate(ctx context.Context, source repoSource, metadata core.ArtifactMetadata, policy core.ArtifactUpdatePolicy) (string, string, error) {
	switch policy.Mode {
	case core.ArtifactUpdateModeStableRelease:
		if source.Owner != "" && source.Name != "" && strings.TrimSpace(moduleTagPrefix(metadata.ArtifactRef.ArtifactID)) == "" {
			release, err := latestGitHubReleaseForUpdate(ctx, source.Owner, source.Name)
			if err != nil {
				return "", "", err
			}
			if isStableSemverTag(release) {
				return strings.TrimSpace(release), "latest stable published release", nil
			}
		}
		tag, err := gitLatestStableSemverTagForUpdate(ctx, source.RepoRoot, metadata.ArtifactRef.ArtifactID)
		if err != nil {
			return "", "", err
		}
		if strings.TrimSpace(tag) == "" {
			return "", "no matching stable tag is available", nil
		}
		if strings.TrimSpace(moduleTagPrefix(metadata.ArtifactRef.ArtifactID)) != "" {
			return strings.TrimSpace(tag), "latest stable module tag", nil
		}
		return strings.TrimSpace(tag), "latest stable semver tag", nil
	case core.ArtifactUpdateModeFloatingBranch:
		tracked := strings.TrimSpace(policy.TrackedBranch)
		if tracked == "" {
			tracked = strings.TrimSpace(metadata.ArtifactRef.Branch)
		}
		if tracked == "" {
			return "", "", fmt.Errorf("tracked branch is empty")
		}
		return tracked, "tracked branch head", nil
	default:
		return "", "pinned policy", nil
	}
}

// resolveUpdateTargetCommit resolves the concrete commit hash for one update ref.
func resolveUpdateTargetCommit(ctx context.Context, repoRoot string, requestedRef string) (string, error) {
	requestedRef = strings.TrimSpace(requestedRef)
	if requestedRef == "" {
		return "", fmt.Errorf("requested ref is empty")
	}
	commit, err := runGit(ctx, repoRoot, "rev-parse", requestedRef)
	if err != nil {
		return "", err
	}
	return strings.TrimSpace(commit), nil
}

// shouldUpdateWithFullEnrichment reports whether update execution should request full enrichment.
func shouldUpdateWithFullEnrichment(metadata core.ArtifactMetadata) bool {
	return strings.TrimSpace(metadata.EnrichmentMode) == core.EnrichmentModeFull || metadata.SummaryAvailable
}

// executeArtifactUpdatePlan executes one actionable lineage update through the existing inspect pipeline.
func (r *Runner) executeArtifactUpdatePlan(ctx context.Context, options updateOptions, plan artifactUpdatePlan) error {
	if !plan.ActionClass.actionable() {
		return nil
	}
	inspectOptions := inspectOptions{
		SourceURL:   plan.Metadata.SourceURL,
		ArtifactID:  plan.Metadata.ArtifactRef.ArtifactID,
		Branch:      plan.Metadata.ArtifactRef.Branch,
		Ref:         plan.RequestedRef,
		Interactive: false,
		Enrich:      plan.Enrich,
		GraphRef:    strings.TrimSpace(options.GraphRef),
		DgraphAddr:  strings.TrimSpace(options.DgraphAddr),
	}
	return runInspectWithOptionsForUpdate(r, ctx, inspectOptions)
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
		mode := plan.modeString()
		if mode == "" {
			mode = "unknown"
		}
		line := fmt.Sprintf("- %s  mode=%s  action=%s", plan.artifactRefString(), mode, plan.ActionClass)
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
		baseline, err := buildUpdatePolicyForModeSelection(metadata, core.ArtifactUpdateMode(modeExplicit))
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
			if exactTag, ok := exactSemverTagFromDescribe(metadata.GitDescribe); ok {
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

// resolveModeSelectionPolicy chooses the persisted policy shape for one mode-selection request.
func resolveModeSelectionPolicy(metadata core.ArtifactMetadata, resolution updatePolicyResolution, mode core.ArtifactUpdateMode, preserveCurrent bool) (*core.ArtifactUpdatePolicy, error) {
	if preserveCurrent && resolution.Policy != nil && resolution.Policy.Mode == mode {
		cloned := resolution.Policy.Clone()
		if cloned != nil {
			return cloned, nil
		}
	}
	return buildUpdatePolicyForModeSelection(metadata, mode)
}

// buildUpdatePolicyForModeSelection derives one explicit persisted policy for a TUI mode-selection request.
func buildUpdatePolicyForModeSelection(metadata core.ArtifactMetadata, mode core.ArtifactUpdateMode) (*core.ArtifactUpdatePolicy, error) {
	policy := &core.ArtifactUpdatePolicy{Mode: mode}
	switch mode {
	case core.ArtifactUpdateModeStableRelease:
		policy.SelectorKind, policy.SelectorValue = stableReleaseSelectorForMetadata(metadata)
	case core.ArtifactUpdateModeFloatingBranch:
		trackedBranch := strings.TrimSpace(metadata.ArtifactRef.Branch)
		if trackedBranch == "" {
			return nil, fmt.Errorf("tracked branch is missing")
		}
		policy.SelectorKind = core.ArtifactUpdateSelectorKindBranchHead
		policy.SelectorValue = trackedBranch
		policy.TrackedBranch = trackedBranch
	case core.ArtifactUpdateModePinned:
		policy.SelectorKind, policy.SelectorValue, policy.AllowPrerelease = pinnedSelectorForMetadata(metadata)
	default:
		return nil, fmt.Errorf("update policy mode %q is invalid", mode)
	}
	if err := policy.Validate(); err != nil {
		return nil, err
	}
	return policy, nil
}

// stableReleaseSelectorForMetadata picks the best stable selector metadata for persisted stable-release tracking.
func stableReleaseSelectorForMetadata(metadata core.ArtifactMetadata) (core.ArtifactUpdateSelectorKind, string) {
	exactTag, exactTagOK := exactSemverTagFromDescribe(metadata.GitDescribe)
	if exactTagOK && isStableSemverTag(exactTag) {
		if isRootReleaseSelection(metadata.ArtifactRef.ArtifactID, metadata.LatestRelease, exactTag) {
			return core.ArtifactUpdateSelectorKindRelease, exactTag
		}
		return core.ArtifactUpdateSelectorKindVersionTag, exactTag
	}
	if strings.TrimSpace(moduleTagPrefix(metadata.ArtifactRef.ArtifactID)) == "" && isStableSemverTag(metadata.LatestRelease) {
		return core.ArtifactUpdateSelectorKindRelease, strings.TrimSpace(metadata.LatestRelease)
	}
	if isStableSemverTag(metadata.LatestTag) {
		return core.ArtifactUpdateSelectorKindVersionTag, strings.TrimSpace(metadata.LatestTag)
	}
	return core.ArtifactUpdateSelectorKindVersionTag, ""
}

// pinnedSelectorForMetadata picks the best explicit selector to preserve a lineage as pinned.
func pinnedSelectorForMetadata(metadata core.ArtifactMetadata) (core.ArtifactUpdateSelectorKind, string, bool) {
	if commit := strings.TrimSpace(metadata.TargetCommit); commit != "" {
		return core.ArtifactUpdateSelectorKindCommit, commit, false
	}
	if commit := strings.TrimSpace(metadata.LastStructuralCommit); commit != "" {
		return core.ArtifactUpdateSelectorKindCommit, commit, false
	}
	if exactTag, ok := exactSemverTagFromDescribe(metadata.GitDescribe); ok {
		if parsed, semverOK := parseSemverTag(exactTag); semverOK && parsed.Pre != "" {
			return core.ArtifactUpdateSelectorKindPrereleaseTag, exactTag, true
		}
		return core.ArtifactUpdateSelectorKindVersionTag, exactTag, false
	}
	if branch := strings.TrimSpace(metadata.ArtifactRef.Branch); branch != "" {
		return core.ArtifactUpdateSelectorKindBranchHead, branch, false
	}
	return core.ArtifactUpdateSelectorKindCommit, "", false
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
