// Package update owns backend planning and execution support for ingested-source updates.
package update

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os/exec"
	"sort"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// PlanMetadata resolves one lineage into a dry-run backend update plan.
func (s *Service) PlanMetadata(ctx context.Context, metadata core.ArtifactMetadata) LineagePlan {
	if s == nil {
		return LineagePlan{Metadata: metadata, ActionClass: ActionBlocked, Err: fmt.Errorf("update service is nil"), Reason: "update service is nil"}
	}
	var (
		source    Source
		sourceErr error
	)
	if s.groupNeedsSource([]core.ArtifactMetadata{metadata}) {
		source, sourceErr = s.resolveGroupSource(ctx, groupKeyForMetadata(metadata, ResolveStoredOrInferredPolicy(metadata)), []core.ArtifactMetadata{metadata})
		if source.Cleanup != nil {
			defer func() {
				_ = source.Cleanup(true)
			}()
		}
	}
	return s.planMetadata(ctx, metadata, source, sourceErr)
}

// PlanAllGroups builds grouped repo/branch dry-run plans for every stored lineage in metadata.
func (s *Service) PlanAllGroups(ctx context.Context, filter PlanFilter) ([]RepoBranchPlan, error) {
	if s == nil {
		return nil, fmt.Errorf("update service is nil")
	}
	metadatas, err := s.loadAllMetadata(ctx)
	if err != nil {
		return nil, err
	}
	grouped := map[string][]core.ArtifactMetadata{}
	keys := map[string]RepoBranchKey{}
	for _, metadata := range metadatas {
		resolution := ResolveStoredOrInferredPolicy(metadata)
		if !matchesModeFilter(resolution.Policy, strings.TrimSpace(filter.Mode)) {
			continue
		}
		key := groupKeyForMetadata(metadata, resolution)
		serialized := key.String()
		grouped[serialized] = append(grouped[serialized], metadata)
		keys[serialized] = key
	}
	ordered := make([]string, 0, len(keys))
	for key := range keys {
		ordered = append(ordered, key)
	}
	sort.Strings(ordered)
	plans := make([]RepoBranchPlan, 0, len(ordered))
	for _, serialized := range ordered {
		plan := s.planRepoBranchGroup(ctx, keys[serialized], grouped[serialized])
		if filter.OnlyOutdated && !plan.Selectable {
			continue
		}
		plans = append(plans, plan)
	}
	return plans, nil
}

// planRepoBranchGroup builds one grouped repo/branch plan from stored metadata rows.
func (s *Service) planRepoBranchGroup(ctx context.Context, key RepoBranchKey, metadatas []core.ArtifactMetadata) RepoBranchPlan {
	sort.SliceStable(metadatas, func(left int, right int) bool {
		if metadatas[left].ArtifactRef.ArtifactID != metadatas[right].ArtifactRef.ArtifactID {
			return metadatas[left].ArtifactRef.ArtifactID < metadatas[right].ArtifactRef.ArtifactID
		}
		return metadatas[left].ArtifactRef.Branch < metadatas[right].ArtifactRef.Branch
	})
	var (
		source    Source
		sourceErr error
	)
	if s.groupNeedsSource(metadatas) {
		source, sourceErr = s.resolveGroupSource(ctx, key, metadatas)
	}
	if source.Cleanup != nil {
		defer func() {
			_ = source.Cleanup(true)
		}()
	}
	lineages := make([]LineagePlan, 0, len(metadatas))
	for _, metadata := range metadatas {
		lineages = append(lineages, s.planMetadata(ctx, metadata, source, sourceErr))
	}
	return summarizeRepoBranchPlan(key, lineages)
}

// planMetadata builds one lineage plan using an optional shared repo source.
func (s *Service) planMetadata(ctx context.Context, metadata core.ArtifactMetadata, source Source, sourceErr error) LineagePlan {
	resolution := ResolveStoredOrInferredPolicy(metadata)
	plan := LineagePlan{
		Metadata:   metadata,
		Resolution: resolution,
		Policy:     resolution.Policy,
	}
	if resolution.ConfirmRequired {
		plan.ActionClass = ActionConfirmRequired
		plan.Reason = strings.TrimSpace(resolution.ConfirmationReason)
		return plan
	}
	if plan.Policy == nil {
		plan.ActionClass = ActionConfirmRequired
		plan.Reason = "update policy is missing"
		return plan
	}
	if plan.Policy.Mode == core.ArtifactUpdateModePinned {
		plan.ActionClass = ActionNoOp
		plan.Reason = "pinned policy"
		return plan
	}
	if sourceErr != nil {
		plan.ActionClass = ActionBlocked
		plan.Err = sourceErr
		plan.Reason = sourceErr.Error()
		return plan
	}
	if strings.TrimSpace(source.RepoRoot) == "" {
		plan.ActionClass = ActionBlocked
		plan.Err = fmt.Errorf("repo source is unavailable")
		plan.Reason = "repo source is unavailable"
		return plan
	}
	requestedRef, reason, err := s.ResolveRequestedRef(ctx, source, metadata, *plan.Policy)
	if err != nil {
		plan.ActionClass = ActionBlocked
		plan.Err = err
		plan.Reason = err.Error()
		return plan
	}
	plan.RequestedRef = requestedRef
	plan.Reason = reason
	if strings.TrimSpace(requestedRef) == "" {
		plan.ActionClass = ActionNoOp
		if plan.Reason == "" {
			plan.Reason = "no newer target available"
		}
		return plan
	}
	targetCommit, err := s.resolveTargetCommit(ctx, source.RepoRoot, requestedRef)
	if err != nil {
		plan.ActionClass = ActionBlocked
		plan.Err = err
		plan.Reason = err.Error()
		return plan
	}
	plan.TargetCommit = targetCommit
	mode := inferUpdateEnrichmentMode(metadata)
	plan.EnrichmentMode = mode
	if _, ok := resumeSnapshotForIncompleteFullEnrichment(metadata, mode, targetCommit); ok {
		plan.ActionClass = ActionStructuralEnrichmentUpdate
		plan.Reason = "resume incomplete full enrichment"
		return plan
	}
	if _, ok := duplicateCommitRefreshSnapshot(metadata, mode, targetCommit); ok {
		if UpdateDuplicateCommitIsNoOp(metadata, *plan.Policy, plan.RequestedRef, targetCommit) {
			plan.ActionClass = ActionNoOp
			plan.Reason = UpdateDuplicateCommitNoOpReason(*plan.Policy)
			return plan
		}
		plan.ActionClass = ActionMetadataRefresh
		plan.Reason = "refresh metadata for already satisfied commit"
		return plan
	}
	if err := ensureCommitNotInIngestLedger(mode, metadata.IngestSnapshotLedger, targetCommit); err != nil {
		plan.ActionClass = ActionNoOp
		plan.Reason = err.Error()
		return plan
	}
	if err := ensureCommitMonotonic(ctx, source.RepoRoot, mode, lastCommitForMode(metadata, mode), targetCommit); err != nil {
		plan.ActionClass = ActionBlocked
		plan.Err = err
		plan.Reason = err.Error()
		return plan
	}
	backfill, err := isBackfillCommit(ctx, source.RepoRoot, metadata.LastStructuralCommit, targetCommit)
	if err != nil {
		plan.ActionClass = ActionBlocked
		plan.Err = err
		plan.Reason = err.Error()
		return plan
	}
	switch strings.TrimSpace(mode) {
	case core.EnrichmentModeFull:
		plan.ActionClass = ActionStructuralEnrichmentUpdate
		if backfill {
			plan.Reason = "structural backfill plus full enrichment"
		} else {
			plan.Reason = "structural update plus full enrichment"
		}
		return plan
	case core.EnrichmentModeEmbeddingsOnly:
		plan.ActionClass = ActionStructuralEmbeddingsUpdate
		if backfill {
			plan.Reason = "structural backfill plus embeddings"
		} else {
			plan.Reason = "structural update plus embeddings"
		}
		return plan
	}
	plan.ActionClass = ActionStructuralUpdate
	if backfill {
		plan.Reason = "structural backfill"
	} else {
		plan.Reason = "structural update"
	}
	return plan
}

// ResolveRequestedRef resolves the ref/tag/branch that update execution should request next.
func (s *Service) ResolveRequestedRef(ctx context.Context, source Source, metadata core.ArtifactMetadata, policy core.ArtifactUpdatePolicy) (string, string, error) {
	switch policy.Mode {
	case core.ArtifactUpdateModeStableRelease:
		if s.latestRelease != nil && source.Owner != "" && source.Name != "" && strings.TrimSpace(moduleTagPrefix(metadata.ArtifactRef.ArtifactID)) == "" {
			release, err := s.latestRelease(ctx, source.Owner, source.Name)
			if err != nil {
				return "", "", err
			}
			if isStableSemverTag(release) {
				return strings.TrimSpace(release), "latest stable published release", nil
			}
		}
		tag, err := s.latestStableTag(ctx, source.RepoRoot, metadata.ArtifactRef.ArtifactID)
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

// groupNeedsSource reports whether any grouped lineage still needs remote/source resolution.
func (s *Service) groupNeedsSource(metadatas []core.ArtifactMetadata) bool {
	for _, metadata := range metadatas {
		resolution := ResolveStoredOrInferredPolicy(metadata)
		if resolution.ConfirmRequired || resolution.Policy == nil {
			continue
		}
		if resolution.Policy.Mode == core.ArtifactUpdateModePinned {
			continue
		}
		return true
	}
	return false
}

// resolveGroupSource resolves one shared repo source for a repo/branch group.
func (s *Service) resolveGroupSource(ctx context.Context, key RepoBranchKey, metadatas []core.ArtifactMetadata) (Source, error) {
	sourceURL := strings.TrimSpace(key.SourceURL)
	if sourceURL == "" {
		for _, metadata := range metadatas {
			if strings.TrimSpace(metadata.SourceURL) != "" {
				sourceURL = strings.TrimSpace(metadata.SourceURL)
				break
			}
		}
	}
	if sourceURL == "" {
		return Source{}, fmt.Errorf("source_url is missing")
	}
	return s.resolveSource(SourceRequest{
		SourceURL: sourceURL,
		RunID:     planningRunID(key),
		TempDir:   s.tempBase,
		Ctx:       ctx,
	})
}

// loadAllMetadata loads every stored artifact lineage metadata row.
func (s *Service) loadAllMetadata(ctx context.Context) ([]core.ArtifactMetadata, error) {
	if s == nil || s.storage == nil {
		return nil, fmt.Errorf("update storage is nil")
	}
	raw, err := s.storage.Query(ctx, `{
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
	metadatas := make([]core.ArtifactMetadata, 0, len(rows))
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
		metadata, ok, err := s.storage.LoadArtifactMetadata(ctx, ref)
		if err != nil {
			return nil, err
		}
		if !ok {
			continue
		}
		metadatas = append(metadatas, metadata)
	}
	sort.SliceStable(metadatas, func(left int, right int) bool {
		if metadatas[left].ArtifactRef.ArtifactID != metadatas[right].ArtifactRef.ArtifactID {
			return metadatas[left].ArtifactRef.ArtifactID < metadatas[right].ArtifactRef.ArtifactID
		}
		return metadatas[left].ArtifactRef.Branch < metadatas[right].ArtifactRef.Branch
	})
	return metadatas, nil
}

// matchesModeFilter reports whether the effective policy matches one requested mode filter.
func matchesModeFilter(policy *core.ArtifactUpdatePolicy, mode string) bool {
	mode = strings.TrimSpace(mode)
	if mode == "" {
		return true
	}
	if policy == nil {
		return false
	}
	return strings.EqualFold(string(policy.Mode), mode)
}

// groupKeyForMetadata derives one repo/branch grouping key from stored metadata and policy resolution.
func groupKeyForMetadata(metadata core.ArtifactMetadata, resolution PolicyResolution) RepoBranchKey {
	trackedBranch := strings.TrimSpace(metadata.ArtifactRef.Branch)
	if resolution.Policy != nil && strings.TrimSpace(resolution.Policy.TrackedBranch) != "" {
		trackedBranch = strings.TrimSpace(resolution.Policy.TrackedBranch)
	}
	sourceURL := strings.TrimSpace(metadata.SourceURL)
	sourceIdentity := strings.TrimSpace(metadata.SourceID)
	if sourceIdentity == "" {
		if sourceURL != "" {
			sourceIdentity = strings.TrimSpace(sourceURL)
		} else {
			sourceIdentity = rootArtifactIdentity(metadata.ArtifactRef.ArtifactID)
		}
	}
	return RepoBranchKey{
		SourceIdentity: sourceIdentity,
		SourceURL:      sourceURL,
		TrackedBranch:  trackedBranch,
	}
}

// summarizeRepoBranchPlan collapses grouped lineage plans into one repo/branch row.
func summarizeRepoBranchPlan(key RepoBranchKey, lineages []LineagePlan) RepoBranchPlan {
	plan := RepoBranchPlan{
		Key:      key,
		Display:  key.DisplayLabel(),
		Lineages: append([]LineagePlan{}, lineages...),
	}
	if len(lineages) == 0 {
		plan.ActionClass = ActionNoOp
		plan.Reason = "no matching lineages"
		return plan
	}
	modeSet := map[string]struct{}{}
	actionableCount := 0
	confirmCount := 0
	blockedCount := 0
	noOpCount := 0
	policyTargets := make([]string, 0, 1)
	for _, lineage := range lineages {
		if mode := strings.TrimSpace(lineage.ModeString()); mode != "" {
			modeSet[mode] = struct{}{}
		}
		switch lineage.ActionClass {
		case ActionMetadataRefresh, ActionStructuralUpdate, ActionStructuralEmbeddingsUpdate, ActionStructuralEnrichmentUpdate:
			actionableCount++
			plan.ActionableArtifactRefs = append(plan.ActionableArtifactRefs, lineage.ArtifactRefString())
		case ActionConfirmRequired:
			confirmCount++
			policyTargets = append(policyTargets, lineage.ArtifactRefString())
		case ActionBlocked:
			blockedCount++
		default:
			noOpCount++
		}
	}
	switch len(modeSet) {
	case 0:
		plan.Mode = ""
	case 1:
		for mode := range modeSet {
			plan.Mode = mode
		}
	default:
		plan.Mode = "mixed"
	}
	if len(policyTargets) == 1 {
		plan.PolicyArtifactRef = strings.TrimSpace(policyTargets[0])
	} else if len(lineages) == 1 {
		plan.PolicyArtifactRef = lineages[0].ArtifactRefString()
	}
	plan.Selectable = len(plan.ActionableArtifactRefs) > 0
	if len(lineages) == 1 {
		lineage := lineages[0]
		plan.ActionClass = lineage.ActionClass
		plan.Reason = strings.TrimSpace(lineage.Reason)
		plan.RequestedRef = strings.TrimSpace(lineage.RequestedRef)
		plan.TargetCommit = strings.TrimSpace(lineage.TargetCommit)
		return plan
	}
	switch {
	case actionableCount > 0:
		plan.ActionClass = dominantActionClass(lineages)
	case confirmCount > 0:
		plan.ActionClass = ActionConfirmRequired
	case blockedCount > 0:
		plan.ActionClass = ActionBlocked
	default:
		plan.ActionClass = ActionNoOp
	}
	plan.Reason = summarizeGroupCounts(actionableCount, confirmCount, blockedCount, noOpCount)
	return plan
}

// dominantActionClass picks the highest-impact actionable class present in the grouped lineages.
func dominantActionClass(lineages []LineagePlan) ActionClass {
	class := ActionMetadataRefresh
	for _, lineage := range lineages {
		switch lineage.ActionClass {
		case ActionStructuralEnrichmentUpdate:
			return ActionStructuralEnrichmentUpdate
		case ActionStructuralEmbeddingsUpdate:
			if class != ActionStructuralEnrichmentUpdate {
				class = ActionStructuralEmbeddingsUpdate
			}
		case ActionStructuralUpdate:
			if class == ActionMetadataRefresh || class == "" {
				class = ActionStructuralUpdate
			}
		case ActionMetadataRefresh:
			if class == "" {
				class = ActionMetadataRefresh
			}
		}
	}
	if class == "" {
		return ActionNoOp
	}
	return class
}

// summarizeGroupCounts renders grouped lineage state into one compact sentence.
func summarizeGroupCounts(actionableCount int, confirmCount int, blockedCount int, noOpCount int) string {
	parts := make([]string, 0, 4)
	if actionableCount > 0 {
		parts = append(parts, fmt.Sprintf("%d lineage(s) require update work", actionableCount))
	}
	if confirmCount > 0 {
		parts = append(parts, fmt.Sprintf("%d lineage(s) need explicit update policy", confirmCount))
	}
	if blockedCount > 0 {
		parts = append(parts, fmt.Sprintf("%d lineage(s) are blocked", blockedCount))
	}
	if noOpCount > 0 {
		parts = append(parts, fmt.Sprintf("%d lineage(s) are already current", noOpCount))
	}
	if len(parts) == 0 {
		return "no lineage state is available"
	}
	return strings.Join(parts, "; ")
}

// planningRunID builds one isolated temp clone run id for group dry-run planning.
func planningRunID(key RepoBranchKey) string {
	replacer := strings.NewReplacer("/", "-", "@", "-", ":", "-", "|", "-")
	return fmt.Sprintf("update-plan-%s-%d", replacer.Replace(key.String()), time.Now().UTC().UnixNano())
}

// inferUpdateEnrichmentMode reports which ingest mode update execution should preserve.
func inferUpdateEnrichmentMode(metadata core.ArtifactMetadata) string {
	switch strings.TrimSpace(metadata.EnrichmentMode) {
	case core.EnrichmentModeStructuralOnly, core.EnrichmentModeEmbeddingsOnly, core.EnrichmentModeFull:
		return strings.TrimSpace(metadata.EnrichmentMode)
	}
	switch strings.TrimSpace(metadata.EmbeddingMode) {
	case core.EmbeddingModeSummaryContentDocstring:
		return core.EnrichmentModeFull
	case core.EmbeddingModeContentDocstring:
		return core.EnrichmentModeEmbeddingsOnly
	}
	if metadata.SummaryAvailable {
		return core.EnrichmentModeFull
	}
	return core.EnrichmentModeStructuralOnly
}

// lastCommitForMode returns the last successful commit for the ingest mode.
func lastCommitForMode(metadata core.ArtifactMetadata, mode string) string {
	switch mode {
	case core.EnrichmentModeEmbeddingsOnly:
		return metadata.LastEmbeddingCommit
	case core.EnrichmentModeFull:
		return metadata.LastEnrichmentCommit
	default:
		return metadata.LastStructuralCommit
	}
}

// ensureCommitMonotonic validates one commit stays on the same ancestry lineage.
func ensureCommitMonotonic(ctx context.Context, repoRoot, mode, lastCommit, currentCommit string) error {
	lastCommit = strings.TrimSpace(lastCommit)
	currentCommit = strings.TrimSpace(currentCommit)
	if lastCommit == "" {
		return nil
	}
	if currentCommit == "" {
		return fmt.Errorf("current commit is empty")
	}
	if currentCommit == lastCommit {
		return fmt.Errorf("latest commit %s already ingested for %s", currentCommit, mode)
	}
	ancestor, err := gitIsAncestor(ctx, repoRoot, lastCommit, currentCommit)
	if err != nil {
		return err
	}
	if !ancestor {
		descendant, err := gitIsAncestor(ctx, repoRoot, currentCommit, lastCommit)
		if err != nil {
			return err
		}
		if !descendant {
			return fmt.Errorf("latest commit %s diverges from last %s commit %s", currentCommit, mode, lastCommit)
		}
	}
	return nil
}

// isBackfillCommit reports whether currentCommit is older than lastCommit but on the same lineage.
func isBackfillCommit(ctx context.Context, repoRoot, lastCommit, currentCommit string) (bool, error) {
	lastCommit = strings.TrimSpace(lastCommit)
	currentCommit = strings.TrimSpace(currentCommit)
	if lastCommit == "" || currentCommit == "" || lastCommit == currentCommit {
		return false, nil
	}
	lastAncestor, err := gitIsAncestor(ctx, repoRoot, lastCommit, currentCommit)
	if err != nil {
		return false, err
	}
	currentAncestor, err := gitIsAncestor(ctx, repoRoot, currentCommit, lastCommit)
	if err != nil {
		return false, err
	}
	if !lastAncestor && !currentAncestor {
		return false, fmt.Errorf("latest commit %s diverges from last commit %s", currentCommit, lastCommit)
	}
	return currentAncestor, nil
}

// ensureCommitNotInIngestLedger fails when one commit already exists in the structural ingest ledger.
func ensureCommitNotInIngestLedger(mode string, ledger []core.SnapshotEntry, currentCommit string) error {
	currentCommit = strings.TrimSpace(currentCommit)
	if currentCommit == "" {
		return fmt.Errorf("current commit is empty")
	}
	for _, entry := range ledger {
		existingCommit := strings.TrimSpace(entry.Commit)
		if existingCommit == "" {
			continue
		}
		if !strings.EqualFold(existingCommit, currentCommit) {
			continue
		}
		if snapshot := entry.SnapshotValue(); snapshot > 0 {
			return fmt.Errorf("commit %s is already ingested for this branch lineage at snapshot %d (%s)", currentCommit, snapshot, mode)
		}
		return fmt.Errorf("commit %s is already ingested for this branch lineage (%s)", currentCommit, mode)
	}
	return nil
}

// duplicateCommitRefreshSnapshot reports whether the requested mode is already satisfied for the commit and can refresh metadata without re-ingesting.
func duplicateCommitRefreshSnapshot(metadata core.ArtifactMetadata, mode string, currentCommit string) (int64, bool) {
	currentCommit = strings.TrimSpace(currentCommit)
	if currentCommit == "" {
		return 0, false
	}
	snapshot := snapshotForCommit(metadata.IngestSnapshotLedger, currentCommit)
	if snapshot == 0 && strings.EqualFold(strings.TrimSpace(metadata.LastStructuralCommit), currentCommit) {
		snapshot = metadata.IngestSnapshot
	}
	if snapshot <= 0 {
		return 0, false
	}
	switch strings.TrimSpace(mode) {
	case core.EnrichmentModeFull:
		if strings.EqualFold(strings.TrimSpace(metadata.LastEnrichmentCommit), currentCommit) && metadata.EnrichmentStatus == core.EnrichmentStatusComplete {
			return snapshot, true
		}
	case core.EnrichmentModeEmbeddingsOnly:
		if strings.EqualFold(strings.TrimSpace(metadata.LastEmbeddingCommit), currentCommit) {
			return snapshot, true
		}
		if strings.EqualFold(strings.TrimSpace(metadata.LastEnrichmentCommit), currentCommit) && metadata.EnrichmentStatus == core.EnrichmentStatusComplete {
			return snapshot, true
		}
	default:
		if strings.EqualFold(strings.TrimSpace(metadata.LastStructuralCommit), currentCommit) {
			return snapshot, true
		}
	}
	return 0, false
}

// resumeSnapshotForIncompleteFullEnrichment reports whether one commit should resume enrichment instead of failing duplicate-ingest guardrails.
func resumeSnapshotForIncompleteFullEnrichment(metadata core.ArtifactMetadata, mode string, currentCommit string) (int64, bool) {
	if strings.TrimSpace(mode) != core.EnrichmentModeFull {
		return 0, false
	}
	currentCommit = strings.TrimSpace(currentCommit)
	if currentCommit == "" {
		return 0, false
	}
	lastStructural := strings.TrimSpace(metadata.LastStructuralCommit)
	if !strings.EqualFold(lastStructural, currentCommit) {
		return 0, false
	}
	lastEnrichment := strings.TrimSpace(metadata.LastEnrichmentCommit)
	if strings.EqualFold(lastEnrichment, currentCommit) && metadata.EnrichmentStatus == core.EnrichmentStatusComplete {
		return 0, false
	}
	snapshot := snapshotForCommit(metadata.IngestSnapshotLedger, currentCommit)
	if snapshot == 0 {
		snapshot = metadata.IngestSnapshot
	}
	if snapshot <= 0 {
		return 0, false
	}
	return snapshot, true
}

// snapshotForCommit resolves one snapshot version for the commit from the ingest ledger.
func snapshotForCommit(ledger []core.SnapshotEntry, currentCommit string) int64 {
	currentCommit = strings.TrimSpace(currentCommit)
	if currentCommit == "" {
		return 0
	}
	var snapshot int64
	for _, entry := range ledger {
		if !strings.EqualFold(strings.TrimSpace(entry.Commit), currentCommit) {
			continue
		}
		if value := entry.SnapshotValue(); value > snapshot {
			snapshot = value
		}
	}
	return snapshot
}

// gitIsAncestor reports whether baseCommit is an ancestor of headCommit.
func gitIsAncestor(ctx context.Context, repoRoot, baseCommit, headCommit string) (bool, error) {
	if strings.TrimSpace(repoRoot) == "" {
		return false, fmt.Errorf("repo root is empty")
	}
	if _, err := exec.LookPath("git"); err != nil {
		return false, fmt.Errorf("git not found on PATH")
	}
	cmd := exec.CommandContext(ctx, "git", "merge-base", "--is-ancestor", baseCommit, headCommit)
	cmd.Dir = repoRoot
	if err := cmd.Run(); err != nil {
		var exitErr *exec.ExitError
		if errors.As(err, &exitErr) && exitErr.ExitCode() == 1 {
			return false, nil
		}
		return false, fmt.Errorf("git merge-base --is-ancestor %s %s: %w", baseCommit, headCommit, err)
	}
	return true, nil
}

// parseArtifactRef converts one artifact_ref string into a structured artifact ref.
func parseArtifactRef(value string) (core.ArtifactRef, error) {
	value = strings.TrimSpace(value)
	if value == "" {
		return core.ArtifactRef{}, fmt.Errorf("artifact_ref is empty")
	}
	parts := strings.SplitN(value, "@", 2)
	ref := core.ArtifactRef{ArtifactID: strings.TrimSpace(parts[0])}
	if ref.ArtifactID == "" {
		return core.ArtifactRef{}, fmt.Errorf("artifact_ref artifact_id is empty")
	}
	if len(parts) == 2 {
		ref.Branch = strings.TrimSpace(parts[1])
	}
	return ref, nil
}
