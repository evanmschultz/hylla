// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strings"

	dgraphledger "github.com/evanmschultz/hylla/internal/adapters/ledger/dgraph"
	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/activation"
	"github.com/evanmschultz/hylla/internal/ports"
)

// cliDiscardLogger implements ports.Logger without emitting logs.
type cliDiscardLogger struct{}

// Debug drops one debug log message.
func (cliDiscardLogger) Debug(string, ...any) {}

// Info drops one info log message.
func (cliDiscardLogger) Info(string, ...any) {}

// Warn drops one warning log message.
func (cliDiscardLogger) Warn(string, ...any) {}

// Error drops one error log message.
func (cliDiscardLogger) Error(string, ...any) {}

// With returns the same discard logger for chained logging.
func (cliDiscardLogger) With(...any) ports.Logger { return cliDiscardLogger{} }

// SetLevel is a no-op for the discard logger.
func (cliDiscardLogger) SetLevel(ports.LogLevel) {}

// SetReportTimestamp is a no-op for the discard logger.
func (cliDiscardLogger) SetReportTimestamp(bool) {}

// SetReportCaller is a no-op for the discard logger.
func (cliDiscardLogger) SetReportCaller(bool) {}

// SetTimeFormat is a no-op for the discard logger.
func (cliDiscardLogger) SetTimeFormat(string) {}

// SetPrefix is a no-op for the discard logger.
func (cliDiscardLogger) SetPrefix(string) {}

// repoDeleteAuditCheck captures one backend audit bucket and its remaining node count.
type repoDeleteAuditCheck struct {
	label string
	count int
}

// repoDeleteAuditReport captures backend post-delete audit results.
type repoDeleteAuditReport struct {
	repoID         string
	branch         string
	scopeLabel     string
	remainingCount int
	checks         []repoDeleteAuditCheck
}

// clean reports whether the audit found any remaining repo-owned nodes.
func (r repoDeleteAuditReport) clean() bool {
	return r.remainingCount == 0
}

// activateSnapshot updates artifact metadata and index state for a snapshot.
func activateSnapshot(ctx context.Context, storage ports.StoragePort, addr string, logger ports.Logger, req activation.ActivateRequest) error {
	if storage == nil {
		return fmt.Errorf("storage is nil")
	}
	var (
		ledger ports.LedgerPort
		client *dgraphstore.Client
	)
	if storageLedger, ok := storage.(ports.LedgerPort); ok {
		ledger = storageLedger
	} else {
		if strings.TrimSpace(addr) == "" {
			return fmt.Errorf("dgraph address is empty")
		}
		var err error
		client, err = dgraphstore.Open(addr)
		if err != nil {
			return fmt.Errorf("ledger client: %w", err)
		}
		defer func() {
			_ = client.Close()
		}()
		ledger, err = dgraphledger.NewLedger(client)
		if err != nil {
			return fmt.Errorf("ledger: %w", err)
		}
	}
	service, err := activation.NewService(storage, ledger, logger)
	if err != nil {
		return err
	}
	if err := service.Activate(ctx, req); err != nil {
		return err
	}
	return nil
}

// copyBranchSnapshot copies one source branch snapshot lineage into a target branch.
func copyBranchSnapshot(ctx context.Context, storage ports.StoragePort, addr string, logger ports.Logger, req activation.CopyBranchRequest) error {
	if storage == nil {
		return fmt.Errorf("storage is nil")
	}
	var (
		ledger ports.LedgerPort
		client *dgraphstore.Client
	)
	if storageLedger, ok := storage.(ports.LedgerPort); ok {
		ledger = storageLedger
	} else {
		if strings.TrimSpace(addr) == "" {
			return fmt.Errorf("dgraph address is empty")
		}
		var err error
		client, err = dgraphstore.Open(addr)
		if err != nil {
			return fmt.Errorf("ledger client: %w", err)
		}
		defer func() {
			_ = client.Close()
		}()
		ledger, err = dgraphledger.NewLedger(client)
		if err != nil {
			return fmt.Errorf("ledger: %w", err)
		}
	}
	service, err := activation.NewService(storage, ledger, logger)
	if err != nil {
		return err
	}
	if err := service.CopyBranch(ctx, req); err != nil {
		return err
	}
	return nil
}

// rollbackBootstrappedBranch removes a newly copied branch when later ingest steps fail.
func rollbackBootstrappedBranch(ctx context.Context, storage ports.StoragePort, addr string, logger ports.Logger, repoRef core.ArtifactRef) error {
	if logger == nil {
		logger = cliDiscardLogger{}
	}
	if ctx == nil {
		ctx = context.Background()
	} else {
		ctx = context.WithoutCancel(ctx)
	}
	return deleteRepoBranch(ctx, storage, addr, logger, repoRef.ArtifactID, repoRef.Branch)
}

// deleteRepo removes all ingested branches and the repo index for one repo.
func deleteRepo(ctx context.Context, storage ports.StoragePort, addr string, logger ports.Logger, repoID string) error {
	if storage == nil {
		return fmt.Errorf("storage is nil")
	}
	repoID = strings.TrimSpace(repoID)
	if repoID == "" {
		return fmt.Errorf("artifact_id is empty")
	}
	var (
		ledger ports.LedgerPort
		client *dgraphstore.Client
	)
	if storageLedger, ok := storage.(ports.LedgerPort); ok {
		ledger = storageLedger
	} else {
		if strings.TrimSpace(addr) == "" {
			return fmt.Errorf("dgraph address is empty")
		}
		var err error
		client, err = dgraphstore.Open(addr)
		if err != nil {
			return fmt.Errorf("ledger client: %w", err)
		}
		defer func() {
			_ = client.Close()
		}()
		ledger, err = dgraphledger.NewLedger(client)
		if err != nil {
			return fmt.Errorf("ledger: %w", err)
		}
	}
	service, err := activation.NewService(storage, ledger, logger)
	if err != nil {
		return err
	}
	index, indexOK, err := storage.LoadArtifactIndex(ctx, repoID)
	if err != nil {
		return err
	}
	refs, err := repoDeleteRefs(ctx, storage, repoID)
	if err != nil {
		return err
	}
	if len(refs) == 0 {
		if indexOK && len(index.Branches) == 0 {
			if err := storage.DeleteArtifactIndex(ctx, repoID); err != nil {
				return fmt.Errorf("delete repo index %q: %w", repoID, err)
			}
		}
		return nil
	}
	for _, repoRef := range refs {
		if err := service.DeleteBranch(ctx, repoRef); err != nil {
			return fmt.Errorf("delete branch %s: %w", repoRef.String(), err)
		}
	}
	return nil
}

// deleteRepoBranch removes one ingested branch lineage for a repo.
func deleteRepoBranch(ctx context.Context, storage ports.StoragePort, addr string, logger ports.Logger, repoID string, branch string) error {
	if storage == nil {
		return fmt.Errorf("storage is nil")
	}
	repoID = strings.TrimSpace(repoID)
	if repoID == "" {
		return fmt.Errorf("artifact_id is empty")
	}
	branch = strings.TrimSpace(branch)
	if branch == "" {
		return fmt.Errorf("branch is empty")
	}
	var (
		ledger ports.LedgerPort
		client *dgraphstore.Client
	)
	if storageLedger, ok := storage.(ports.LedgerPort); ok {
		ledger = storageLedger
	} else {
		if strings.TrimSpace(addr) == "" {
			return fmt.Errorf("dgraph address is empty")
		}
		var err error
		client, err = dgraphstore.Open(addr)
		if err != nil {
			return fmt.Errorf("ledger client: %w", err)
		}
		defer func() {
			_ = client.Close()
		}()
		ledger, err = dgraphledger.NewLedger(client)
		if err != nil {
			return fmt.Errorf("ledger: %w", err)
		}
	}
	service, err := activation.NewService(storage, ledger, logger)
	if err != nil {
		return err
	}
	refs, err := repoDeleteRefs(ctx, storage, repoID)
	if err != nil {
		return err
	}
	for _, repoRef := range refs {
		if strings.TrimSpace(repoRef.Branch) != branch {
			continue
		}
		if err := service.DeleteBranch(ctx, repoRef); err != nil {
			return fmt.Errorf("delete branch %s: %w", repoRef.String(), err)
		}
		return nil
	}
	return fmt.Errorf("branch %q for repo %q was not found", branch, repoID)
}

// repoDeleteRefs collects branch-scoped repo refs that should be removed for one repo.
func repoDeleteRefs(ctx context.Context, storage ports.StoragePort, repoID string) ([]core.ArtifactRef, error) {
	repoID = strings.TrimSpace(repoID)
	if repoID == "" {
		return nil, fmt.Errorf("artifact_id is empty")
	}
	refSet := map[string]core.ArtifactRef{}
	index, ok, err := storage.LoadArtifactIndex(ctx, repoID)
	if err != nil {
		return nil, err
	}
	if ok {
		for _, branch := range index.Branches {
			if strings.TrimSpace(branch.ArtifactRef.ArtifactID) != repoID {
				continue
			}
			key := strings.TrimSpace(branch.ArtifactRef.String())
			if key == "" {
				continue
			}
			refSet[key] = branch.ArtifactRef
		}
	}
	query := fmt.Sprintf(`{
  metadata(func: eq(artifact_id, %q)) @filter(type(artifact.Metadata)) { artifact_id branch }
}`, repoID)
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return nil, fmt.Errorf("query repo branches: %w", err)
	}
	raw = parseDgraphDataEnvelope(raw)
	var result struct {
		Metadata []struct {
			ArtifactID string `json:"artifact_id"`
			Branch     string `json:"branch"`
		} `json:"metadata"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("decode repo branches: %w", err)
	}
	for _, row := range result.Metadata {
		if strings.TrimSpace(row.ArtifactID) != repoID {
			continue
		}
		repoRef := core.ArtifactRef{ArtifactID: repoID, Branch: strings.TrimSpace(row.Branch)}
		key := strings.TrimSpace(repoRef.String())
		if key == "" {
			continue
		}
		refSet[key] = repoRef
	}
	if len(refSet) == 0 {
		fallbackQuery := fmt.Sprintf(`{
  refs(func: eq(artifact_id, %q)) { artifact_id branch }
}`, repoID)
		fallbackRaw, fallbackErr := storage.Query(ctx, fallbackQuery, nil)
		if fallbackErr == nil {
			fallbackRaw = parseDgraphDataEnvelope(fallbackRaw)
			var fallback struct {
				Refs []struct {
					ArtifactID string `json:"artifact_id"`
					Branch     string `json:"branch"`
				} `json:"refs"`
			}
			if err := json.Unmarshal(fallbackRaw, &fallback); err == nil {
				for _, row := range fallback.Refs {
					if strings.TrimSpace(row.ArtifactID) != repoID {
						continue
					}
					repoRef := core.ArtifactRef{ArtifactID: repoID, Branch: strings.TrimSpace(row.Branch)}
					key := strings.TrimSpace(repoRef.String())
					if key == "" {
						continue
					}
					refSet[key] = repoRef
				}
			}
		}
	}
	if len(refSet) == 0 {
		if ok {
			return nil, nil
		}
		return nil, fmt.Errorf("repo %q was not found", repoID)
	}
	refs := make([]core.ArtifactRef, 0, len(refSet))
	for _, repoRef := range refSet {
		refs = append(refs, repoRef)
	}
	defaultBranch := ""
	if ok {
		defaultBranch = strings.TrimSpace(index.DefaultBranch)
	}
	sort.Slice(refs, func(left int, right int) bool {
		leftBranch := strings.TrimSpace(refs[left].Branch)
		rightBranch := strings.TrimSpace(refs[right].Branch)
		leftIsDefault := leftBranch == defaultBranch && defaultBranch != ""
		rightIsDefault := rightBranch == defaultBranch && defaultBranch != ""
		if leftIsDefault != rightIsDefault {
			return leftIsDefault
		}
		leftName := strings.ToLower(leftBranch)
		rightName := strings.ToLower(rightBranch)
		if leftName == rightName {
			return strings.ToLower(strings.TrimSpace(refs[left].String())) < strings.ToLower(strings.TrimSpace(refs[right].String()))
		}
		return leftName < rightName
	})
	return refs, nil
}

// auditRepoDelete checks whether a repo-wide delete left any repo-owned nodes behind.
func auditRepoDelete(ctx context.Context, storage ports.StoragePort, repoID string) (repoDeleteAuditReport, error) {
	return auditDeleteScope(ctx, storage, repoID, "")
}

// auditRepoDeleteBranch checks whether a branch delete left any branch-scoped nodes behind.
func auditRepoDeleteBranch(ctx context.Context, storage ports.StoragePort, repoID string, branch string) (repoDeleteAuditReport, error) {
	branch = strings.TrimSpace(branch)
	if branch == "" {
		return repoDeleteAuditReport{}, fmt.Errorf("branch is empty")
	}
	return auditDeleteScope(ctx, storage, repoID, branch)
}

// auditDeleteScope queries remaining repo-owned nodes for either a repo-wide or branch-scoped delete target.
func auditDeleteScope(ctx context.Context, storage ports.StoragePort, repoID string, branch string) (repoDeleteAuditReport, error) {
	if storage == nil {
		return repoDeleteAuditReport{}, fmt.Errorf("storage is nil")
	}
	repoID = strings.TrimSpace(repoID)
	if repoID == "" {
		return repoDeleteAuditReport{}, fmt.Errorf("artifact_id is empty")
	}
	branch = strings.TrimSpace(branch)
	report := repoDeleteAuditReport{
		repoID:     repoID,
		branch:     branch,
		scopeLabel: repoID,
	}
	index, indexOK, err := storage.LoadArtifactIndex(ctx, repoID)
	if err != nil {
		return repoDeleteAuditReport{}, fmt.Errorf("load repo index for delete audit: %w", err)
	}
	if branch != "" {
		report.scopeLabel = core.ArtifactRef{ArtifactID: repoID, Branch: branch}.String()
	}
	repoRefFilter := strings.TrimSpace(auditDeleteScopeFilter(branch))
	repoIDFilter := strings.TrimSpace(auditDeleteRepoIDScopeFilter(branch))
	scopePredicate := "artifact_ref"
	scopeValue := report.scopeLabel
	unexpectedRepoRefValue := repoID
	if branch == "" {
		scopePredicate = "artifact_id"
		scopeValue = repoID
	} else {
		unexpectedRepoRefValue = report.scopeLabel
	}
	query := fmt.Sprintf(
		`{
  repo_index(func: eq(artifact_id, %q)) @filter(type(artifact.Index)) {
    count(uid)
  }
  repo_metadata(func: eq(%s, %q)) @filter(%s) {
    count(uid)
  }
  code_projects(func: eq(%s, %q)) @filter(%s) {
    count(uid)
  }
  code_packages(func: eq(%s, %q)) @filter(%s) {
    count(uid)
  }
  code_blocks(func: eq(%s, %q)) @filter(%s) {
    count(uid)
  }
  ingest_tasks(func: eq(%s, %q)) @filter(%s) {
    count(uid)
  }
  unexpected_repo_ref(func: eq(artifact_ref, %q)) @filter(%s) {
    count(uid)
  }
  unexpected_repo_id(func: eq(artifact_id, %q)) @filter(%s) {
    count(uid)
  }
}`, repoID,
		scopePredicate, scopeValue, repoRefFilterWithType(repoRefFilter, "type(artifact.Metadata)"),
		scopePredicate, scopeValue, repoRefFilterWithType(repoRefFilter, "type(code.Project)"),
		scopePredicate, scopeValue, repoRefFilterWithType(repoRefFilter, "type(code.Package)"),
		scopePredicate, scopeValue, repoRefFilterWithType(repoRefFilter, "type(code.Block)"),
		scopePredicate, scopeValue, repoRefFilterWithType(repoRefFilter, "type(ingest.Task)"),
		unexpectedRepoRefValue, repoRefFilterWithType(repoRefFilter, repoDeleteUnexpectedRepoRefFilter()),
		repoID, repoIDFilterWithType(repoIDFilter, repoDeleteUnexpectedRepoIDFilter(branch == "")),
	)
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return repoDeleteAuditReport{}, fmt.Errorf("query delete audit: %w", err)
	}
	raw = parseDgraphDataEnvelope(raw)
	var result struct {
		ArtifactIndex []struct {
			Count int `json:"count"`
		} `json:"repo_index"`
		ArtifactMetadata []struct {
			Count int `json:"count"`
		} `json:"repo_metadata"`
		CodeProjects []struct {
			Count int `json:"count"`
		} `json:"code_projects"`
		CodePackages []struct {
			Count int `json:"count"`
		} `json:"code_packages"`
		CodeBlocks []struct {
			Count int `json:"count"`
		} `json:"code_blocks"`
		IngestTasks []struct {
			Count int `json:"count"`
		} `json:"ingest_tasks"`
		UnexpectedRepoRef []struct {
			Count int `json:"count"`
		} `json:"unexpected_repo_ref"`
		UnexpectedRepoID []struct {
			Count int `json:"count"`
		} `json:"unexpected_repo_id"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return repoDeleteAuditReport{}, fmt.Errorf("decode delete audit: %w", err)
	}
	if branch == "" {
		report.checks = append(report.checks, repoDeleteAuditCheck{label: "artifact.Index", count: firstAuditCount(result.ArtifactIndex)})
	} else if indexOK {
		report.checks = append(report.checks, repoDeleteAuditCheck{label: "artifact.Index branch entry", count: repoIndexBranchCount(index, branch)})
	}
	report.checks = append(
		report.checks,
		repoDeleteAuditCheck{label: "artifact.Metadata", count: firstAuditCount(result.ArtifactMetadata)},
		repoDeleteAuditCheck{label: "code.Project", count: firstAuditCount(result.CodeProjects)},
		repoDeleteAuditCheck{label: "code.Package", count: firstAuditCount(result.CodePackages)},
		repoDeleteAuditCheck{label: "code.Block", count: firstAuditCount(result.CodeBlocks)},
		repoDeleteAuditCheck{label: "ingest.Task", count: firstAuditCount(result.IngestTasks)},
		repoDeleteAuditCheck{label: "unexpected artifact_ref nodes", count: firstAuditCount(result.UnexpectedRepoRef)},
		repoDeleteAuditCheck{label: "unexpected artifact_id nodes", count: firstAuditCount(result.UnexpectedRepoID)},
	)
	for _, check := range report.checks {
		report.remainingCount += check.count
	}
	return report, nil
}

// repoIndexBranchCount reports how many repo index branch entries still point at the target branch lineage.
func repoIndexBranchCount(index core.ArtifactIndex, branch string) int {
	branch = strings.TrimSpace(branch)
	if branch == "" {
		return 0
	}
	count := 0
	for _, entry := range index.Branches {
		if strings.TrimSpace(entry.ArtifactRef.Branch) == branch {
			count++
		}
	}
	return count
}

// auditDeleteScopeFilter returns a Dgraph filter clause for artifact_ref-scoped audit queries.
func auditDeleteScopeFilter(branch string) string {
	branch = strings.TrimSpace(branch)
	if branch == "" {
		return ""
	}
	return fmt.Sprintf("eq(branch, %q)", branch)
}

// auditDeleteRepoIDScopeFilter returns a Dgraph filter clause for artifact_id-scoped audit queries.
func auditDeleteRepoIDScopeFilter(branch string) string {
	return auditDeleteScopeFilter(branch)
}

// repoRefFilterWithType joins a artifact_ref scope filter with a type predicate.
func repoRefFilterWithType(scopeFilter string, typeFilter string) string {
	return joinAuditFilters(scopeFilter, typeFilter)
}

// repoIDFilterWithType joins a artifact_id scope filter with a type predicate.
func repoIDFilterWithType(scopeFilter string, typeFilter string) string {
	return joinAuditFilters(scopeFilter, typeFilter)
}

// joinAuditFilters joins non-empty Dgraph audit filter clauses with AND.
func joinAuditFilters(filters ...string) string {
	clean := make([]string, 0, len(filters))
	for _, filter := range filters {
		filter = strings.TrimSpace(filter)
		if filter == "" {
			continue
		}
		clean = append(clean, filter)
	}
	return strings.Join(clean, " AND ")
}

// repoDeleteUnexpectedRepoRefFilter captures leftover artifact_ref-scoped nodes outside the known delete-owned types.
func repoDeleteUnexpectedRepoRefFilter() string {
	return "NOT (type(artifact.Metadata) OR type(code.Project) OR type(code.Package) OR type(code.Block) OR type(ingest.Task))"
}

// repoDeleteUnexpectedRepoIDFilter captures leftover artifact_id-scoped nodes outside the known delete-owned types.
func repoDeleteUnexpectedRepoIDFilter(includeRepoIndex bool) string {
	filters := []string{"type(artifact.Metadata)", "type(code.Project)", "type(code.Package)", "type(code.Block)", "type(ingest.Task)"}
	if includeRepoIndex {
		filters = append(filters, "type(artifact.Index)")
	}
	return fmt.Sprintf("NOT (%s)", strings.Join(filters, " OR "))
}

// firstAuditCount returns the first Dgraph count row or zero when none are present.
func firstAuditCount(rows []struct {
	Count int `json:"count"`
},
) int {
	if len(rows) == 0 {
		return 0
	}
	return rows[0].Count
}

// parseDgraphDataEnvelope unwraps a Dgraph JSON response when it is nested under `data`.
func parseDgraphDataEnvelope(raw []byte) []byte {
	var envelope struct {
		Data json.RawMessage `json:"data"`
	}
	if err := json.Unmarshal(raw, &envelope); err == nil && len(envelope.Data) > 0 {
		return envelope.Data
	}
	return raw
}
