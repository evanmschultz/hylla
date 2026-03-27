// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/cli/tui"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	updatepkg "github.com/evanmschultz/hylla/internal/update"
)

const repoUpdatePickerLimit = 200

// UpdateArtifactOptions returns grouped repo/branch update rows for the TUI picker.
func (s *tuiService) UpdateArtifactOptions(ctx context.Context) ([]tui.UpdateArtifactOption, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	updateService, err := s.resolveUpdateService()
	if err != nil {
		return nil, err
	}
	groupPlans, err := updateService.PlanAllGroups(ctx, updatepkg.PlanFilter{})
	if err != nil {
		return nil, err
	}
	options := make([]tui.UpdateArtifactOption, 0, len(groupPlans))
	for _, plan := range groupPlans {
		options = append(options, groupedUpdateOption(plan))
	}
	sort.SliceStable(options, func(left int, right int) bool {
		leftLabel := strings.ToLower(strings.TrimSpace(options[left].Display))
		rightLabel := strings.ToLower(strings.TrimSpace(options[right].Display))
		if leftLabel != rightLabel {
			return leftLabel < rightLabel
		}
		return strings.ToLower(strings.TrimSpace(options[left].TargetID)) < strings.ToLower(strings.TrimSpace(options[right].TargetID))
	})
	if len(options) > repoUpdatePickerLimit {
		options = append([]tui.UpdateArtifactOption{}, options[:repoUpdatePickerLimit]...)
	}
	return options, nil
}

// StartUpdateArtifacts launches one background update process and registers it in the TUI process list.
func (s *tuiService) StartUpdateArtifacts(ctx context.Context, req tui.UpdateArtifactsRequest) (*tui.InspectInstance, error) {
	if s == nil || s.session == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	if ctx == nil {
		ctx = context.Background()
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	targetIDs := normalizeUpdateRequestTargetIDs(req.TargetIDs)
	if len(targetIDs) == 0 {
		return nil, fmt.Errorf("no update targets were selected")
	}
	instanceID := s.nextInspectInstanceID()
	logs, log, logCloser, err := s.newInspectProcessLogger(instanceID, nil, true)
	if err != nil {
		return nil, err
	}
	updateCtx, cancel := context.WithCancel(ctx)
	done := make(chan error, 1)
	instance := &inspectInstance{
		ID:        instanceID,
		Title:     updateProcessTitle(targetIDs),
		StartedAt: time.Now(),
		Logs:      logs,
		Done:      done,
		Cancel:    cancel,
		status:    "running",
	}
	s.appendInspectRun(instance)
	go func() {
		defer func() {
			if logCloser != nil {
				_ = logCloser.Close()
			}
		}()
		runner := NewRunner(log, s.runner.storage, s.runner.config, s.runner.schema, s.runner.options)
		log.Info("update run starting", "targets", len(targetIDs))
		if err := s.runUpdateArtifacts(updateCtx, runner, tui.UpdateArtifactsRequest{TargetIDs: targetIDs}, log); err != nil {
			if errors.Is(err, context.Canceled) || errors.Is(updateCtx.Err(), context.Canceled) {
				log.Info("update run canceled", "targets", len(targetIDs))
				instance.setStatus("stopped")
				done <- nil
				return
			}
			log.Error("update run failed", "targets", len(targetIDs), "err", err)
			instance.setStatus("error")
			done <- err
			return
		}
		log.Info("update run completed", "targets", len(targetIDs))
		instance.setStatus("completed")
		done <- nil
	}()
	return s.toTUIInspectInstance(instance), nil
}

// UpdateArtifacts executes one batch update for the selected grouped repo/branch targets.
func (s *tuiService) UpdateArtifacts(ctx context.Context, req tui.UpdateArtifactsRequest) error {
	return s.runUpdateArtifacts(ctx, s.runner, req, s.runner.logger)
}

// runUpdateArtifacts resolves selected grouped targets and executes actionable lineages.
func (s *tuiService) runUpdateArtifacts(ctx context.Context, runner *Runner, req tui.UpdateArtifactsRequest, log ports.Logger) error {
	if s == nil || s.runner == nil {
		return fmt.Errorf("tui service is not initialized")
	}
	if runner == nil {
		return fmt.Errorf("update runner is not initialized")
	}
	updateService, err := s.resolveUpdateService()
	if err != nil {
		return err
	}
	targetIDs := normalizeUpdateRequestTargetIDs(req.TargetIDs)
	if len(targetIDs) == 0 {
		return fmt.Errorf("no update targets were selected")
	}
	if log != nil {
		log.Debug("update target selection resolved", "targets", len(targetIDs))
	}
	groupPlans, err := updateService.PlanAllGroups(ctx, updatepkg.PlanFilter{})
	if err != nil {
		return err
	}
	groupByID := make(map[string]updatepkg.RepoBranchPlan, len(groupPlans))
	for _, groupPlan := range groupPlans {
		groupByID[groupPlan.Key.String()] = groupPlan
	}
	artifactRefs := make([]string, 0, len(targetIDs))
	seenRefs := map[string]struct{}{}
	for _, targetID := range targetIDs {
		groupPlan, ok := groupByID[targetID]
		if !ok {
			return fmt.Errorf("update target %q is no longer available", targetID)
		}
		if len(groupPlan.ActionableArtifactRefs) == 0 {
			reason := strings.TrimSpace(groupPlan.Reason)
			if reason == "" {
				reason = "update target is not actionable"
			}
			return fmt.Errorf("update target %s is not actionable: %s", strings.TrimSpace(groupPlan.Display), reason)
		}
		if log != nil {
			log.Info(
				"update target queued",
				"target", strings.TrimSpace(groupPlan.Display),
				"lineages", len(groupPlan.ActionableArtifactRefs),
				"mode", strings.TrimSpace(groupPlan.Mode),
			)
		}
		for _, artifactRefValue := range groupPlan.ActionableArtifactRefs {
			artifactRefValue = strings.TrimSpace(artifactRefValue)
			if artifactRefValue == "" {
				continue
			}
			if _, ok := seenRefs[artifactRefValue]; ok {
				continue
			}
			seenRefs[artifactRefValue] = struct{}{}
			artifactRefs = append(artifactRefs, artifactRefValue)
		}
	}
	storage, err := s.resolveUpdatePickerStorage()
	if err != nil {
		return err
	}
	executablePlans := make([]artifactUpdatePlan, 0, len(artifactRefs))
	for _, artifactRefValue := range artifactRefs {
		ref, err := resolveUpdateArtifactRef(ctx, storage, artifactRefValue, "", s.runner.logger)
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
		plan := updateService.PlanMetadata(ctx, metadata)
		if plan.Err != nil {
			return fmt.Errorf("plan update for %s: %w", ref.String(), plan.Err)
		}
		if !plan.ActionClass.Actionable() {
			reason := strings.TrimSpace(plan.Reason)
			if reason == "" {
				reason = "update is not actionable"
			}
			return fmt.Errorf("artifact %s is not actionable: %s", ref.String(), reason)
		}
		executablePlans = append(executablePlans, plan)
	}
	_, err = executeArtifactUpdatePlans(ctx, executablePlans, func(execCtx context.Context, plan artifactUpdatePlan) error {
		if log != nil {
			log.Info(
				"executing artifact update",
				"artifact_ref", plan.ArtifactRefString(),
				"action", string(plan.ActionClass),
				"ref", strings.TrimSpace(plan.RequestedRef),
			)
		}
		if err := runner.executeArtifactUpdatePlan(execCtx, updateOptions{}, plan); err != nil {
			if log != nil {
				log.Error("artifact update failed", "artifact_ref", plan.ArtifactRefString(), "err", err)
			}
			return err
		}
		if log != nil {
			log.Debug("artifact update completed", "artifact_ref", plan.ArtifactRefString())
		}
		return nil
	})
	return err
}

// SetUpdatePolicy persists one explicit update policy selection from the TUI.
func (s *tuiService) SetUpdatePolicy(ctx context.Context, req tui.UpdatePolicyRequest) error {
	if s == nil || s.runner == nil {
		return fmt.Errorf("tui service is not initialized")
	}
	storage, err := s.resolveUpdatePickerStorage()
	if err != nil {
		return err
	}
	artifactRefValue := strings.TrimSpace(req.ArtifactRef)
	if artifactRefValue == "" {
		return fmt.Errorf("artifact_ref is empty")
	}
	mode := core.ArtifactUpdateMode(strings.TrimSpace(req.Mode))
	ref, err := resolveUpdateArtifactRef(ctx, storage, artifactRefValue, "", s.runner.logger)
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
	policy, err := updatepkg.ResolveModeSelectionPolicy(metadata, resolution, mode, true)
	if err != nil {
		return err
	}
	metadata.UpdatePolicy = policy.Clone()
	return storage.UpsertArtifactMetadata(ctx, metadata)
}

// resolveUpdatePickerStorage resolves the Dgraph storage backing TUI update flows.
func (s *tuiService) resolveUpdatePickerStorage() (ports.StoragePort, error) {
	if s == nil || s.runner == nil {
		return nil, fmt.Errorf("tui service is not initialized")
	}
	return s.runner.resolveUpdateStorage("", "")
}

// resolveUpdateService constructs the backend update service used by the TUI adapter.
func (s *tuiService) resolveUpdateService() (*updatepkg.Service, error) {
	storage, err := s.resolveUpdatePickerStorage()
	if err != nil {
		return nil, err
	}
	return s.runner.newUpdateService(storage)
}

// groupedUpdateOption converts one backend repo/branch plan into a TUI picker row.
func groupedUpdateOption(plan updatepkg.RepoBranchPlan) tui.UpdateArtifactOption {
	return tui.UpdateArtifactOption{
		TargetID:          plan.Key.String(),
		Display:           strings.TrimSpace(plan.Display),
		Branch:            strings.TrimSpace(plan.Key.TrackedBranch),
		Mode:              strings.TrimSpace(plan.Mode),
		ActionClass:       string(plan.ActionClass),
		Reason:            strings.TrimSpace(plan.Reason),
		RequestedRef:      strings.TrimSpace(plan.RequestedRef),
		TargetCommit:      strings.TrimSpace(plan.TargetCommit),
		Selectable:        plan.Selectable,
		LineageCount:      len(plan.Lineages),
		ActionableCount:   len(plan.ActionableArtifactRefs),
		ArtifactRefs:      append([]string{}, plan.ActionableArtifactRefs...),
		LineageRefs:       groupedLineageRefs(plan),
		PolicyArtifactRef: strings.TrimSpace(plan.PolicyArtifactRef),
		PolicyMode:        groupedPolicyMode(plan),
	}
}

// groupedLineageRefs returns every stored lineage ref grouped under one target.
func groupedLineageRefs(plan updatepkg.RepoBranchPlan) []string {
	refs := make([]string, 0, len(plan.Lineages))
	for _, lineage := range plan.Lineages {
		if artifactRef := strings.TrimSpace(lineage.ArtifactRefString()); artifactRef != "" {
			refs = append(refs, artifactRef)
		}
	}
	return refs
}

// groupedPolicyMode returns the effective mode for the editable lineage inside one grouped target.
func groupedPolicyMode(plan updatepkg.RepoBranchPlan) string {
	policyArtifactRef := strings.TrimSpace(plan.PolicyArtifactRef)
	if policyArtifactRef == "" {
		return ""
	}
	for _, lineage := range plan.Lineages {
		if strings.TrimSpace(lineage.ArtifactRefString()) != policyArtifactRef {
			continue
		}
		return strings.TrimSpace(lineage.ModeString())
	}
	return ""
}

// normalizeUpdateRequestTargetIDs trims, de-duplicates, and preserves picker order for target selections.
func normalizeUpdateRequestTargetIDs(values []string) []string {
	normalized := make([]string, 0, len(values))
	seen := map[string]struct{}{}
	for _, value := range values {
		value = strings.TrimSpace(value)
		if value == "" {
			continue
		}
		if _, ok := seen[value]; ok {
			continue
		}
		seen[value] = struct{}{}
		normalized = append(normalized, value)
	}
	return normalized
}

// repoUpdateDisplay renders one artifact lineage label for update pickers and previews.
func repoUpdateDisplay(ref core.ArtifactRef) string {
	repoID := strings.TrimSpace(ref.ArtifactID)
	repoLabel, ok := ownerRepoFromRepoID(repoID)
	if !ok {
		repoLabel = repoID
	} else {
		rootID := "github.com/" + repoLabel
		if strings.HasPrefix(repoID, rootID+"/") {
			repoLabel += strings.TrimPrefix(repoID, rootID)
		}
	}
	branch := strings.TrimSpace(ref.Branch)
	if branch == "" {
		return repoLabel
	}
	return repoLabel + "@" + branch
}

// updateProcessTitle renders one concise process title for a managed update run.
func updateProcessTitle(targetIDs []string) string {
	targetIDs = normalizeUpdateRequestTargetIDs(targetIDs)
	if len(targetIDs) == 1 {
		return "Update " + updateProcessTargetLabel(targetIDs[0])
	}
	return fmt.Sprintf("Update %d targets", len(targetIDs))
}

// updateProcessTargetLabel renders one grouped target id as the same compact repo/branch label shown in the picker when possible.
func updateProcessTargetLabel(targetID string) string {
	targetID = strings.TrimSpace(targetID)
	if targetID == "" {
		return "selected target"
	}
	parts := strings.SplitN(targetID, "|", 3)
	if len(parts) == 3 {
		key := updatepkg.RepoBranchKey{
			SourceIdentity: strings.TrimSpace(parts[0]),
			SourceURL:      strings.TrimSpace(parts[1]),
			TrackedBranch:  strings.TrimSpace(parts[2]),
		}
		if display := strings.TrimSpace(key.DisplayLabel()); display != "" {
			return display
		}
	}
	return targetID
}
