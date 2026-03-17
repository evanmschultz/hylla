// Package dgraph provides a Dgraph-backed ledger adapter.
package dgraph

import (
	"context"
	"encoding/json"
	"fmt"
	"strconv"
	"strings"
	"time"

	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
)

// Ledger persists ingest tasks in Dgraph.
type Ledger struct {
	// client issues Dgraph queries and mutations for ledger tasks.
	client *dgraphstore.Client
}

// NewLedger constructs a Dgraph-backed ledger.
func NewLedger(client *dgraphstore.Client) (*Ledger, error) {
	if client == nil {
		return nil, fmt.Errorf("dgraph client is nil")
	}
	return &Ledger{client: client}, nil
}

// CreateTasks inserts tasks, skipping any that already exist.
func (l *Ledger) CreateTasks(ctx context.Context, tasks []core.IngestTask) error {
	if l == nil {
		return fmt.Errorf("ledger is nil")
	}
	if len(tasks) == 0 {
		return nil
	}
	existing, err := l.existingTaskUIDs(ctx, tasks)
	if err != nil {
		return err
	}

	builder := &strings.Builder{}
	for i, task := range tasks {
		key := taskKey(task.ArtifactRef, task.TargetID, task.VersionStart)
		if key == "" {
			return fmt.Errorf("task key is empty")
		}
		if _, ok := existing[key]; ok {
			continue
		}
		subject := fmt.Sprintf("_:task%d", i+1)
		writeType(builder, subject, "ingest.Task")
		writeArtifactIdentity(builder, subject, task.ArtifactRef)
		writeString(builder, subject, "source_id", task.SourceID)
		writeString(builder, subject, "node_domain", task.NodeDomain)
		writeString(builder, subject, "target_id", task.TargetID)
		writeInt(builder, subject, "version_start", task.VersionStart)
		writeString(builder, subject, "run_id", task.RunID)
		writeString(builder, subject, "task_status", string(task.Status))
		writeInt(builder, subject, "task_attempts", int64(task.Attempts))
		writeString(builder, subject, "task_error", task.Error)
		writeString(builder, subject, "input_digest", task.InputDigest)
		writeTime(builder, subject, "task_created_at", task.CreatedAt)
		writeTime(builder, subject, "task_updated_at", task.UpdatedAt)
	}
	nquads := strings.TrimSpace(builder.String())
	if nquads == "" {
		return nil
	}
	if err := l.client.MutateNQuads(ctx, nquads); err != nil {
		return fmt.Errorf("create tasks: %w", err)
	}
	return nil
}

// UpdateTask updates mutable fields for a single task.
func (l *Ledger) UpdateTask(ctx context.Context, update core.IngestTaskUpdate) error {
	if l == nil {
		return fmt.Errorf("ledger is nil")
	}
	uid, ok, err := l.taskUID(ctx, update.ArtifactRef, update.TargetID, update.VersionStart)
	if err != nil {
		return err
	}
	if !ok {
		return fmt.Errorf("task not found")
	}
	subject := uidSubject(uid)
	builder := &strings.Builder{}
	writeString(builder, subject, "task_status", string(update.Status))
	writeInt(builder, subject, "task_attempts", int64(update.Attempts))
	writeString(builder, subject, "task_error", update.Error)
	writeString(builder, subject, "input_digest", update.InputDigest)
	writeTime(builder, subject, "task_updated_at", update.UpdatedAt)
	nquads := strings.TrimSpace(builder.String())
	if nquads == "" {
		return nil
	}
	if err := l.client.MutateNQuads(ctx, nquads); err != nil {
		return fmt.Errorf("update task: %w", err)
	}
	return nil
}

// ListTasks returns tasks for the artifact_ref/version_start filtered by status.
func (l *Ledger) ListTasks(ctx context.Context, repoRef core.ArtifactRef, versionStart int64, statuses []core.IngestTaskStatus) ([]core.IngestTask, error) {
	if l == nil {
		return nil, fmt.Errorf("ledger is nil")
	}
	query := buildTaskListQuery(repoRef, versionStart, statuses)
	raw, err := l.client.Query(ctx, query)
	if err != nil {
		return nil, fmt.Errorf("list tasks: %w", err)
	}
	return decodeTasks(raw)
}

// GetTask returns the task for the exact artifact_ref/target/version.
func (l *Ledger) GetTask(ctx context.Context, repoRef core.ArtifactRef, targetID string, versionStart int64) (core.IngestTask, bool, error) {
	if l == nil {
		return core.IngestTask{}, false, fmt.Errorf("ledger is nil")
	}
	query := buildTaskQuery(repoRef, targetID, versionStart, false)
	raw, err := l.client.Query(ctx, query)
	if err != nil {
		return core.IngestTask{}, false, fmt.Errorf("get task: %w", err)
	}
	tasks, err := decodeTasks(raw)
	if err != nil {
		return core.IngestTask{}, false, err
	}
	if len(tasks) == 0 {
		return core.IngestTask{}, false, nil
	}
	return tasks[0], true, nil
}

// LatestTask returns the most recent task before the provided version_start.
func (l *Ledger) LatestTask(ctx context.Context, repoRef core.ArtifactRef, targetID string, beforeVersionStart int64) (core.IngestTask, bool, error) {
	if l == nil {
		return core.IngestTask{}, false, fmt.Errorf("ledger is nil")
	}
	query := buildTaskQuery(repoRef, targetID, beforeVersionStart, true)
	raw, err := l.client.Query(ctx, query)
	if err != nil {
		return core.IngestTask{}, false, fmt.Errorf("latest task: %w", err)
	}
	tasks, err := decodeTasks(raw)
	if err != nil {
		return core.IngestTask{}, false, err
	}
	if len(tasks) == 0 {
		return core.IngestTask{}, false, nil
	}
	return tasks[0], true, nil
}

// existingTaskUIDs loads existing task UIDs for the provided task set.
func (l *Ledger) existingTaskUIDs(ctx context.Context, tasks []core.IngestTask) (map[string]string, error) {
	if len(tasks) == 0 {
		return map[string]string{}, nil
	}
	var (
		repoRef      core.ArtifactRef
		versionStart int64
	)
	targetIDs := make([]string, 0, len(tasks))
	for _, task := range tasks {
		if repoRef.ArtifactID == "" {
			repoRef = task.ArtifactRef
		}
		if versionStart == 0 {
			versionStart = task.VersionStart
		}
		if task.TargetID != "" {
			targetIDs = append(targetIDs, task.TargetID)
		}
	}
	if repoRef.ArtifactID == "" || versionStart == 0 || len(targetIDs) == 0 {
		return map[string]string{}, nil
	}
	query := buildTaskUIDQuery(repoRef, versionStart, targetIDs)
	raw, err := l.client.Query(ctx, query)
	if err != nil {
		return nil, fmt.Errorf("lookup existing tasks: %w", err)
	}
	var result struct {
		Tasks []struct {
			UID      string `json:"uid"`
			TargetID string `json:"target_id"`
		} `json:"tasks"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("parse existing tasks: %w", err)
	}
	existing := make(map[string]string)
	for _, task := range result.Tasks {
		key := taskKey(repoRef, task.TargetID, versionStart)
		if key == "" {
			continue
		}
		existing[key] = task.UID
	}
	return existing, nil
}

// taskUID returns the UID for a task at the exact artifact_ref/target/version.
func (l *Ledger) taskUID(ctx context.Context, repoRef core.ArtifactRef, targetID string, versionStart int64) (string, bool, error) {
	query := buildTaskUIDQuery(repoRef, versionStart, []string{targetID})
	raw, err := l.client.Query(ctx, query)
	if err != nil {
		return "", false, fmt.Errorf("lookup task uid: %w", err)
	}
	var result struct {
		Tasks []struct {
			UID string `json:"uid"`
		} `json:"tasks"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return "", false, fmt.Errorf("parse task uid: %w", err)
	}
	if len(result.Tasks) == 0 {
		return "", false, nil
	}
	return result.Tasks[0].UID, true, nil
}

// buildTaskListQuery builds a DQL query for tasks by status.
func buildTaskListQuery(repoRef core.ArtifactRef, versionStart int64, statuses []core.IngestTaskStatus) string {
	filter := []string{
		"type(ingest.Task)",
		artifactBranchFilter(repoRef),
	}
	if versionStart != 0 {
		filter = append(filter, fmt.Sprintf("eq(version_start, %d)", versionStart))
	}
	if len(statuses) > 0 {
		statusParts := make([]string, 0, len(statuses))
		for _, status := range statuses {
			statusParts = append(statusParts, fmt.Sprintf("eq(task_status, %q)", status))
		}
		filter = append(filter, fmt.Sprintf("(%s)", strings.Join(statusParts, " OR ")))
	}
	return fmt.Sprintf(`{
  tasks(func: eq(artifact_ref, %q)) @filter(%s) {
    uid
    source_id
    artifact_id
    artifact_ref
    branch
    node_domain
    target_id
    version_start
    run_id
    task_status
    task_attempts
    task_error
    input_digest
    task_created_at
    task_updated_at
  }
}`, artifactRefValue(repoRef), joinFilterClauses(filter...))
}

// buildTaskQuery builds a DQL query for a single task or latest task.
func buildTaskQuery(repoRef core.ArtifactRef, targetID string, versionStart int64, latest bool) string {
	filter := []string{
		"type(ingest.Task)",
		artifactBranchFilter(repoRef),
	}
	if targetID != "" {
		filter = append(filter, fmt.Sprintf("eq(target_id, %q)", targetID))
	}
	if versionStart != 0 {
		if latest {
			filter = append(filter, fmt.Sprintf("lt(version_start, %d)", versionStart))
		} else {
			filter = append(filter, fmt.Sprintf("eq(version_start, %d)", versionStart))
		}
	}
	root := fmt.Sprintf("tasks(func: eq(artifact_ref, %q)", artifactRefValue(repoRef))
	if latest {
		root += ", orderdesc: version_start, first: 1"
	}
	root += ")"
	return fmt.Sprintf(`{
  %s @filter(%s) {
    uid
    source_id
    artifact_id
    artifact_ref
    branch
    node_domain
    target_id
    version_start
    run_id
    task_status
    task_attempts
    task_error
    input_digest
    task_created_at
    task_updated_at
  }
}`, root, joinFilterClauses(filter...))
}

// buildTaskUIDQuery builds a DQL query to fetch task UIDs by target IDs.
func buildTaskUIDQuery(repoRef core.ArtifactRef, versionStart int64, targetIDs []string) string {
	parts := make([]string, 0, len(targetIDs))
	for _, id := range targetIDs {
		if strings.TrimSpace(id) == "" {
			continue
		}
		parts = append(parts, fmt.Sprintf("eq(target_id, %q)", id))
	}
	filter := []string{
		"type(ingest.Task)",
		artifactBranchFilter(repoRef),
	}
	if versionStart != 0 {
		filter = append(filter, fmt.Sprintf("eq(version_start, %d)", versionStart))
	}
	if len(parts) > 0 {
		filter = append(filter, fmt.Sprintf("(%s)", strings.Join(parts, " OR ")))
	}
	return fmt.Sprintf(`{
  tasks(func: eq(artifact_ref, %q)) @filter(%s) {
    uid
    target_id
  }
}`, artifactRefValue(repoRef), joinFilterClauses(filter...))
}

// decodeTasks parses Dgraph JSON into ingest tasks.
func decodeTasks(raw []byte) ([]core.IngestTask, error) {
	if len(raw) == 0 {
		return nil, nil
	}
	var result struct {
		Tasks []struct {
			UID         string `json:"uid"`
			SourceID    string `json:"source_id"`
			ArtifactID  string `json:"artifact_id"`
			ArtifactRef string `json:"artifact_ref"`
			Branch      string `json:"branch"`
			NodeDomain  string `json:"node_domain"`
			TargetID    string `json:"target_id"`
			Version     int64  `json:"version_start"`
			RunID       string `json:"run_id"`
			Status      string `json:"task_status"`
			Attempts    int    `json:"task_attempts"`
			Error       string `json:"task_error"`
			InputDigest string `json:"input_digest"`
			CreatedAt   string `json:"task_created_at"`
			UpdatedAt   string `json:"task_updated_at"`
		} `json:"tasks"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, fmt.Errorf("parse tasks: %w", err)
	}
	tasks := make([]core.IngestTask, 0, len(result.Tasks))
	for _, item := range result.Tasks {
		createdAt, _ := time.Parse(time.RFC3339Nano, item.CreatedAt)
		updatedAt, _ := time.Parse(time.RFC3339Nano, item.UpdatedAt)
		artifactID := strings.TrimSpace(item.ArtifactID)
		branch := strings.TrimSpace(item.Branch)
		if parsedArtifactID, parsedBranch := splitArtifactRef(item.ArtifactRef); artifactID == "" {
			artifactID = parsedArtifactID
			if branch == "" {
				branch = parsedBranch
			}
		}
		tasks = append(tasks, core.IngestTask{
			UID:          item.UID,
			SourceID:     item.SourceID,
			ArtifactRef:  core.ArtifactRef{ArtifactID: artifactID, Branch: branch},
			NodeDomain:   item.NodeDomain,
			TargetID:     item.TargetID,
			VersionStart: item.Version,
			RunID:        item.RunID,
			Status:       core.IngestTaskStatus(item.Status),
			Attempts:     item.Attempts,
			Error:        item.Error,
			InputDigest:  item.InputDigest,
			CreatedAt:    createdAt,
			UpdatedAt:    updatedAt,
		})
	}
	return tasks, nil
}

// splitArtifactRef extracts artifact_id and branch from the canonical artifact_ref string.
func splitArtifactRef(value string) (string, string) {
	text := strings.TrimSpace(value)
	if text == "" {
		return "", ""
	}
	artifactID, branch, ok := strings.Cut(text, "@")
	if !ok {
		return text, ""
	}
	return strings.TrimSpace(artifactID), strings.TrimSpace(branch)
}

// uidSubject wraps a uid string for NQuad subjects.
func uidSubject(uid string) string {
	uid = strings.TrimSpace(uid)
	if uid == "" {
		return ""
	}
	if strings.HasPrefix(uid, "<") {
		return uid
	}
	return "<" + uid + ">"
}

// writeType emits a dgraph.type predicate.
func writeType(b *strings.Builder, subject, dgraphType string) {
	if subject == "" || dgraphType == "" {
		return
	}
	fmt.Fprintf(b, "%s <dgraph.type> %s .\n", subject, strconv.Quote(dgraphType))
}

// writeArtifactIdentity writes artifact lineage predicates for a subject.
func writeArtifactIdentity(b *strings.Builder, subject string, ref core.ArtifactRef) {
	writeString(b, subject, "artifact_id", ref.ArtifactID)
	writeString(b, subject, "branch", ref.Branch)
	writeString(b, subject, "artifact_ref", artifactRefValue(ref))
}

// artifactRefValue returns the canonical artifact_ref value stored in Dgraph.
func artifactRefValue(ref core.ArtifactRef) string {
	return strings.TrimSpace(ref.String())
}

// artifactBranchFilter returns a branch filter clause when a branch is provided.
func artifactBranchFilter(ref core.ArtifactRef) string {
	branch := strings.TrimSpace(ref.Branch)
	if branch == "" {
		return ""
	}
	return fmt.Sprintf("eq(branch, %q)", branch)
}

// joinFilterClauses joins non-empty filter clauses with AND.
func joinFilterClauses(clauses ...string) string {
	clean := make([]string, 0, len(clauses))
	for _, clause := range clauses {
		clause = strings.TrimSpace(clause)
		if clause == "" {
			continue
		}
		clean = append(clean, clause)
	}
	return strings.Join(clean, " AND ")
}

// writeString emits a string predicate triple.
func writeString(b *strings.Builder, subject, predicate, value string) {
	if subject == "" || predicate == "" || value == "" {
		return
	}
	fmt.Fprintf(b, "%s <%s> %s .\n", subject, predicate, strconv.Quote(value))
}

// writeInt emits an int predicate triple.
func writeInt(b *strings.Builder, subject, predicate string, value int64) {
	if subject == "" || predicate == "" {
		return
	}
	fmt.Fprintf(b, "%s <%s> %s .\n", subject, predicate, strconv.Quote(strconv.FormatInt(value, 10)))
}

// writeTime emits a datetime predicate triple.
func writeTime(b *strings.Builder, subject, predicate string, value time.Time) {
	if subject == "" || predicate == "" || value.IsZero() {
		return
	}
	writeString(b, subject, predicate, value.UTC().Format(time.RFC3339Nano))
}

// taskKey builds a stable key for a ledger task.
func taskKey(ref core.ArtifactRef, targetID string, versionStart int64) string {
	if ref.ArtifactID == "" || targetID == "" || versionStart == 0 {
		return ""
	}
	return fmt.Sprintf("%s|%s|%d", ref.String(), targetID, versionStart)
}
