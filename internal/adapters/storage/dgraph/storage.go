// Package dgraph provides Dgraph-specific storage adapters.
package dgraph

import (
	"context"
	"encoding/json"
	"fmt"
	"strconv"
	"strings"
	"sync"

	"github.com/evanmschultz/hylla/internal/core"
)

// Storage implements the storage port backed by Dgraph.
type Storage struct {
	addr   string
	schema string
	mu     sync.Mutex
	client *Client
}

// NewStorage prepares a Dgraph-backed storage adapter.
func NewStorage(addr, schema string) (*Storage, error) {
	addr = strings.TrimSpace(addr)
	if addr == "" {
		return nil, fmt.Errorf("dgraph address is empty")
	}
	return &Storage{
		addr:   addr,
		schema: strings.TrimSpace(schema),
	}, nil
}

// InstallSchema applies the configured schema to Dgraph.
func (s *Storage) InstallSchema(ctx context.Context) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	if s.schema == "" {
		return fmt.Errorf("schema is empty")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	if err := client.SetSchema(ctx, s.schema); err != nil {
		return fmt.Errorf("install schema: %w", err)
	}
	return nil
}

// WriteStructural persists a structural ingest batch in Dgraph.
func (s *Storage) WriteStructural(ctx context.Context, batch core.StructuralBatch) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}

	builder := &strings.Builder{}
	idToBlank := make(map[string]string)
	blankFor := func(id string) string {
		if id == "" {
			return ""
		}
		if val, ok := idToBlank[id]; ok {
			return val
		}
		blank := fmt.Sprintf("_:n%d", len(idToBlank)+1)
		idToBlank[id] = blank
		return blank
	}

	for _, project := range batch.Projects {
		subject := blankFor(project.ID)
		writeType(builder, subject, "code.Project")
		writeString(builder, subject, "node_domain", "code")
		writeRepoRef(builder, subject, project.RepoRef)
		writeString(builder, subject, "id", project.ID)
		writeInt(builder, subject, "version_start", project.Version.Start)
		writeInt(builder, subject, "version_end", project.Version.End)
		writeString(builder, subject, "run_id", project.RunID)
		writeString(builder, subject, "go_version", project.GoVersion)
	}

	for _, pkg := range batch.Packages {
		subject := blankFor(pkg.ID)
		writeType(builder, subject, "code.Package")
		writeString(builder, subject, "node_domain", "code")
		writeRepoRef(builder, subject, pkg.RepoRef)
		writeString(builder, subject, "id", pkg.ID)
		writeString(builder, subject, "parent_id", pkg.ParentID)
		writeInt(builder, subject, "version_start", pkg.Version.Start)
		writeInt(builder, subject, "version_end", pkg.Version.End)
		writeString(builder, subject, "run_id", pkg.RunID)
		writeBool(builder, subject, "internal", pkg.Internal)
		writeBool(builder, subject, "is_test", pkg.IsTest)
		writeStrings(builder, subject, "build_goos", pkg.Build.Goos)
		writeStrings(builder, subject, "build_goarch", pkg.Build.Goarch)
		writeStrings(builder, subject, "build_tags", pkg.Build.Tags)
	}

	for _, block := range batch.Blocks {
		subject := blankFor(block.ID)
		writeType(builder, subject, "code.Block")
		writeString(builder, subject, "node_domain", "code")
		writeRepoRef(builder, subject, block.RepoRef)
		writeString(builder, subject, "id", block.ID)
		writeString(builder, subject, "parent_id", block.ParentID)
		writeInt(builder, subject, "version_start", block.Version.Start)
		writeInt(builder, subject, "version_end", block.Version.End)
		writeString(builder, subject, "run_id", block.RunID)
		writeString(builder, subject, "block_kind", string(block.Kind))
		writeString(builder, subject, "visibility", string(block.Visibility))
		writeString(builder, subject, "file_path", block.FilePath)
		writeString(builder, subject, "receiver_type_id", block.ReceiverTypeID)
		writeBool(builder, subject, "internal", block.Internal)
		writeString(builder, subject, "scc_id", block.SCCID)
		writeInt(builder, subject, "scc_size", int64(block.SCCSize))
		writeInt(builder, subject, "level", int64(block.Level))
		writeStrings(builder, subject, "deps_project", block.DepsProject)
		writeStrings(builder, subject, "deps_third_party", block.DepsThirdParty)
		writeStrings(builder, subject, "deps_stdlib", block.DepsStdlib)
		writeBool(builder, subject, "is_test", block.IsTest)
		writeStrings(builder, subject, "build_goos", block.Build.Goos)
		writeStrings(builder, subject, "build_goarch", block.Build.Goarch)
		writeStrings(builder, subject, "build_tags", block.Build.Tags)
	}

	for _, edge := range batch.ContainsEdges {
		from, ok := idToBlank[edge.ParentID]
		if !ok {
			return fmt.Errorf("missing parent node for contains edge: %s", edge.ParentID)
		}
		to, ok := idToBlank[edge.ChildID]
		if !ok {
			return fmt.Errorf("missing child node for contains edge: %s", edge.ChildID)
		}
		fmt.Fprintf(builder, "%s <code.contains> %s .\n", from, to)
	}

	for _, dep := range batch.BlockDependencies {
		from, ok := idToBlank[dep.FromID]
		if !ok {
			return fmt.Errorf("missing source node for dependency edge: %s", dep.FromID)
		}
		to, ok := idToBlank[dep.ToID]
		if !ok {
			return fmt.Errorf("missing target node for dependency edge: %s", dep.ToID)
		}
		facets := formatFacets(dep.Relation, dep.Async, dep.Deferred, dep.Line, dep.Column, dep.ModuleVersion)
		fmt.Fprintf(builder, "%s <code.depends_on> %s%s .\n", from, to, facets)
	}

	for _, dep := range batch.PackageDependencies {
		from, ok := idToBlank[dep.FromID]
		if !ok {
			return fmt.Errorf("missing source package for dependency edge: %s", dep.FromID)
		}
		to, ok := idToBlank[dep.ToID]
		if !ok {
			return fmt.Errorf("missing target package for dependency edge: %s", dep.ToID)
		}
		facets := formatPackageFacets(dep.ModuleVersion)
		fmt.Fprintf(builder, "%s <code.depends_on_package> %s%s .\n", from, to, facets)
	}

	nquads := strings.TrimSpace(builder.String())
	if nquads == "" {
		return nil
	}
	if err := client.MutateNQuads(ctx, nquads); err != nil {
		return fmt.Errorf("write structural batch: %w", err)
	}
	return nil
}

// DeleteRun deletes staged nodes and edges for a run_id under a repo_ref.
func (s *Storage) DeleteRun(ctx context.Context, repoRef core.RepoRef, runID string) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	if strings.TrimSpace(runID) == "" {
		return fmt.Errorf("run id is empty")
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	query := fmt.Sprintf(`{
		q(func: eq(repo_ref, %q)) @filter(eq(run_id, %q)) { uid }
	}`, repoRef.String(), runID)
	raw, err := client.Query(ctx, query)
	if err != nil {
		return fmt.Errorf("query run nodes: %w", err)
	}
	var result struct {
		Q []struct {
			UID string `json:"uid"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return fmt.Errorf("decode run query: %w", err)
	}
	if len(result.Q) == 0 {
		return nil
	}
	builder := &strings.Builder{}
	for _, node := range result.Q {
		fmt.Fprintf(builder, "<%s> * * .\n", node.UID)
	}
	if err := client.DeleteNQuads(ctx, builder.String()); err != nil {
		return fmt.Errorf("delete run data: %w", err)
	}
	return nil
}

// DeleteFilePaths deletes blocks for the repo_ref matching the file paths.
func (s *Storage) DeleteFilePaths(ctx context.Context, repoRef core.RepoRef, paths []string) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	if len(paths) == 0 {
		return nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	filters := make([]string, 0, len(paths))
	for _, path := range paths {
		path = strings.TrimSpace(path)
		if path == "" {
			continue
		}
		filters = append(filters, fmt.Sprintf("eq(file_path, %q)", path))
	}
	if len(filters) == 0 {
		return nil
	}
	query := fmt.Sprintf(`{
		q(func: eq(repo_ref, %q)) @filter(type(code.Block) AND (%s)) { uid }
	}`, repoRef.String(), strings.Join(filters, " OR "))
	raw, err := client.Query(ctx, query)
	if err != nil {
		return fmt.Errorf("query file paths: %w", err)
	}
	var result struct {
		Q []struct {
			UID string `json:"uid"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return fmt.Errorf("decode file path query: %w", err)
	}
	if len(result.Q) == 0 {
		return nil
	}
	builder := &strings.Builder{}
	for _, node := range result.Q {
		fmt.Fprintf(builder, "<%s> * * .\n", node.UID)
	}
	if err := client.DeleteNQuads(ctx, builder.String()); err != nil {
		return fmt.Errorf("delete file path data: %w", err)
	}
	return nil
}

// getClient lazily opens the Dgraph client for the adapter.
func (s *Storage) getClient(ctx context.Context) (*Client, error) {
	if s.client != nil {
		return s.client, nil
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.client != nil {
		return s.client, nil
	}
	client, err := Open(s.addr)
	if err != nil {
		return nil, fmt.Errorf("open dgraph client: %w", err)
	}
	s.client = client
	return client, nil
}

// writeType emits a dgraph.type triple for a subject.
func writeType(b *strings.Builder, subject, dgraphType string) {
	if subject == "" || dgraphType == "" {
		return
	}
	fmt.Fprintf(b, "%s <dgraph.type> %s .\n", subject, strconv.Quote(dgraphType))
}

// writeRepoRef writes repo_ref predicates for a subject.
func writeRepoRef(b *strings.Builder, subject string, ref core.RepoRef) {
	writeString(b, subject, "repo_id", ref.RepoID)
	writeString(b, subject, "branch", ref.Branch)
	writeString(b, subject, "repo_ref", ref.String())
}

// writeString emits a string predicate triple.
func writeString(b *strings.Builder, subject, predicate, value string) {
	if subject == "" || predicate == "" || value == "" {
		return
	}
	fmt.Fprintf(b, "%s <%s> %s .\n", subject, predicate, strconv.Quote(value))
}

// writeStrings emits a repeated string predicate.
func writeStrings(b *strings.Builder, subject, predicate string, values []string) {
	for _, value := range values {
		writeString(b, subject, predicate, value)
	}
}

// writeInt emits an int predicate triple.
func writeInt(b *strings.Builder, subject, predicate string, value int64) {
	if subject == "" || predicate == "" {
		return
	}
	fmt.Fprintf(b, "%s <%s> %s .\n", subject, predicate, strconv.Quote(strconv.FormatInt(value, 10)))
}

// writeBool emits a boolean predicate triple.
func writeBool(b *strings.Builder, subject, predicate string, value bool) {
	if subject == "" || predicate == "" {
		return
	}
	fmt.Fprintf(b, "%s <%s> %s .\n", subject, predicate, strconv.Quote(strconv.FormatBool(value)))
}

// formatFacets builds the Dgraph facet list for a block dependency edge.
func formatFacets(relation core.DependencyRelation, async, deferred bool, line, col int, moduleVersion string) string {
	var parts []string
	if relation != "" {
		parts = append(parts, fmt.Sprintf("relation=%s", strconv.Quote(string(relation))))
	}
	if async {
		parts = append(parts, "async=true")
	}
	if deferred {
		parts = append(parts, "deferred=true")
	}
	if line > 0 {
		parts = append(parts, fmt.Sprintf("line=%d", line))
	}
	if col > 0 {
		parts = append(parts, fmt.Sprintf("col=%d", col))
	}
	if moduleVersion != "" {
		parts = append(parts, fmt.Sprintf("module_version=%s", strconv.Quote(moduleVersion)))
	}
	if len(parts) == 0 {
		return ""
	}
	return " (" + strings.Join(parts, ", ") + ")"
}

// formatPackageFacets builds the Dgraph facet list for package dependencies.
func formatPackageFacets(moduleVersion string) string {
	if moduleVersion == "" {
		return ""
	}
	return " (module_version=" + strconv.Quote(moduleVersion) + ")"
}
