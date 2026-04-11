// Package structural orchestrates structural ingest for code.
package structural

import (
	"context"
	"fmt"
	"go/ast"
	"go/token"
	"go/types"
	"os"
	"path"
	"sort"
	"strings"
	"unicode"

	"github.com/evanmschultz/hylla/internal/core"
	golang "github.com/evanmschultz/hylla/internal/lang/go"
	"github.com/evanmschultz/hylla/internal/lang/go/resolve"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Service coordinates structural ingest of parsed code into storage.
type Service struct {
	parser  ports.ParserPort
	lsp     ports.LSPPort
	storage ports.StoragePort
	logger  ports.Logger
}

// Request describes a structural ingest run for a set of files.
type Request struct {
	ArtifactRef      core.ArtifactRef
	SourceID         string            // SourceID identifies the source container for this ingest.
	SourceKind       core.SourceKind   // SourceKind identifies the source container type.
	ArtifactKind     core.ArtifactKind // ArtifactKind identifies the importable artifact type.
	Language         core.Language     // Language identifies the primary source language.
	RootDir          string            // RootDir is the artifact checkout root used to normalize stored file paths.
	FullSnapshot     bool              // FullSnapshot reports whether this ingest scans a full snapshot rather than a diff range.
	RunID            string
	Version          core.VersionInterval // Version captures the semver interval for this structural row batch.
	Snapshot         core.VersionInterval // Snapshot captures the ingest snapshot interval for this structural row batch.
	VersionSemverStr string               // VersionSemverStr stores the canonical semver string used to open this batch.
	VersionTimestamp int64                // VersionTimestamp stores the commit UNIX timestamp used to open this batch.
	Commit           string               // Commit is the git hash associated with this structural ingest.
	TargetGOOS       string               // TargetGOOS overrides GOOS for build-tag evaluation during structural ingest.
	TargetGOARCH     string               // TargetGOARCH overrides GOARCH for build-tag evaluation during structural ingest.
	BuildTags        []string             // BuildTags applies additional Go build tags (equivalent to `-tags`) during structural ingest.
	DisableWorkspace bool                 // DisableWorkspace turns off ancestor go.work discovery for nested-module ingests.
	FilePaths        []string
	DefinitionPaths  []string // DefinitionPaths lists files whose content changed.
}

// normalizedIntervals returns a request with snapshot intervals defaulted from the legacy version interval when needed.
func (r Request) normalizedIntervals() Request {
	if r.Snapshot.Start <= 0 {
		r.Snapshot.Start = r.Version.Start
	}
	if r.Snapshot.End <= 0 {
		r.Snapshot.End = r.Version.End
	}
	return r
}

// IngestBatchResult captures one structural ingest write plus the materialization summary behind it.
type IngestBatchResult struct {
	Batch   core.StructuralBatch   // Batch is the persisted/reopened structural batch written for the run.
	Summary MaterializationSummary // Summary reports observed, reopened, metadata-only, and direct-definition counts.
}

// NewService builds a structural ingest service with required ports.
func NewService(parser ports.ParserPort, lsp ports.LSPPort, storage ports.StoragePort, loggers ...ports.Logger) (*Service, error) {
	if parser == nil {
		return nil, fmt.Errorf("parser port is nil")
	}
	if lsp == nil {
		return nil, fmt.Errorf("lsp port is nil")
	}
	if storage == nil {
		return nil, fmt.Errorf("storage port is nil")
	}
	var logger ports.Logger
	if len(loggers) > 0 {
		logger = loggers[0]
	}
	return &Service{parser: parser, lsp: lsp, storage: storage, logger: ensureLogger(logger)}, nil
}

// Ingest parses files, builds structural nodes, and writes them to storage.
func (s *Service) Ingest(ctx context.Context, req Request) error {
	_, err := s.IngestWithBatch(ctx, req)
	return err
}

// IngestWithBatch parses files, builds structural nodes, and writes them to storage.
func (s *Service) IngestWithBatch(ctx context.Context, req Request) (core.StructuralBatch, error) {
	result, err := s.IngestWithResult(ctx, req)
	if err != nil {
		return core.StructuralBatch{}, err
	}
	return result.Batch, nil
}

// IngestWithResult parses files, writes structural rows, and returns the persisted batch plus materialization counts.
func (s *Service) IngestWithResult(ctx context.Context, req Request) (IngestBatchResult, error) {
	req = req.normalizedIntervals()
	observed, err := s.BuildBatch(ctx, req)
	if err != nil {
		return IngestBatchResult{}, err
	}
	materialized, err := s.materializeBatch(ctx, req, observed)
	if err != nil {
		return IngestBatchResult{}, err
	}
	batch := materialized.Persisted
	if err := s.applyVersionMetadata(ctx, req, &batch, materialized.DefinitionChanged); err != nil {
		return IngestBatchResult{}, err
	}
	if err := s.storage.WriteStructural(ctx, batch); err != nil {
		if req.RunID != "" {
			if cleanupErr := s.storage.DeleteRun(ctx, req.ArtifactRef, req.RunID); cleanupErr != nil {
				return IngestBatchResult{}, fmt.Errorf("write structural: %w; cleanup run: %v", err, cleanupErr)
			}
		}
		return IngestBatchResult{}, fmt.Errorf("write structural: %w", err)
	}
	if err := s.closePriorVersions(ctx, req, materialized.Observed, batch, materialized.DefinitionChanged); err != nil {
		if req.RunID != "" {
			if cleanupErr := s.storage.DeleteRun(ctx, req.ArtifactRef, req.RunID); cleanupErr != nil {
				return IngestBatchResult{}, fmt.Errorf("close prior versions: %w; cleanup run: %v", err, cleanupErr)
			}
		}
		return IngestBatchResult{}, fmt.Errorf("close prior versions: %w", err)
	}
	summary := summarizeMaterialization(materialized)
	if commit := strings.TrimSpace(req.Commit); commit != "" {
		projectTouched, packageTouched, blockTouched, err := s.storage.TouchOpenStructuralMetadata(ctx, req.ArtifactRef, commit, nil, nil, nil)
		if err != nil {
			return IngestBatchResult{}, fmt.Errorf("touch open structural metadata: %w", err)
		}
		summary.MetadataTouched = BatchCounts{
			Blocks:   blockTouched,
			Packages: packageTouched,
			Projects: projectTouched,
		}
		summary.MetadataOnly = subtractBatchCounts(summary.MetadataTouched, summary.Persisted)
	}
	return IngestBatchResult{
		Batch:   batch,
		Summary: summary,
	}, nil
}

// DeleteFiles closes structural data for removed files.
func (s *Service) DeleteFiles(ctx context.Context, repoRef core.ArtifactRef, rootDir string, versionPaths []string, definitionPaths []string, currentSnapshotStart int64, currentVersionStart int64, commit string, commitTimestampEnd int64) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	if len(versionPaths) == 0 {
		return nil
	}
	normalizedVersionPaths, err := normalizeStoredFilePaths(rootDir, versionPaths)
	if err != nil {
		return err
	}
	if len(normalizedVersionPaths) == 0 {
		return nil
	}
	normalizedDefinitionPaths, err := normalizeStoredFilePaths(rootDir, definitionPaths)
	if err != nil {
		return err
	}
	versionEnd, snapshotEnd, err := s.previousLineageEnds(ctx, repoRef, currentSnapshotStart, currentVersionStart)
	if err != nil {
		return err
	}
	if snapshotEnd == 0 {
		return nil
	}
	commit = strings.TrimSpace(commit)
	packageIDs, err := s.storage.PackageIDsForFilePaths(ctx, repoRef, normalizedVersionPaths)
	if err != nil {
		return err
	}
	if len(normalizedDefinitionPaths) > 0 {
		if err := s.storage.CloseFilePathsDefinition(ctx, repoRef, normalizedDefinitionPaths, versionEnd, snapshotEnd, commit, commitTimestampEnd); err != nil {
			return fmt.Errorf("close file definitions: %w", err)
		}
	}
	if err := s.storage.CloseFilePaths(ctx, repoRef, normalizedVersionPaths, versionEnd, snapshotEnd, commitTimestampEnd); err != nil {
		return fmt.Errorf("close file paths: %w", err)
	}
	if len(packageIDs) == 0 {
		return nil
	}
	emptyPackages, err := s.storage.EmptyPackageIDs(ctx, repoRef, packageIDs)
	if err != nil {
		return err
	}
	if len(emptyPackages) == 0 {
		return nil
	}
	if err := s.storage.ClosePackagesDefinition(ctx, repoRef, emptyPackages, versionEnd, snapshotEnd, commit, commitTimestampEnd, currentSnapshotStart); err != nil {
		return err
	}
	if err := s.storage.ClosePackages(ctx, repoRef, emptyPackages, versionEnd, snapshotEnd, commitTimestampEnd, currentSnapshotStart); err != nil {
		return err
	}
	projectIDs, err := s.storage.ProjectIDsForPackageIDs(ctx, repoRef, emptyPackages)
	if err != nil {
		return err
	}
	if len(projectIDs) == 0 {
		return nil
	}
	emptyProjects, err := s.storage.EmptyProjectIDs(ctx, repoRef, projectIDs)
	if err != nil {
		return err
	}
	if len(emptyProjects) == 0 {
		return nil
	}
	if err := s.storage.CloseProjectsDefinition(ctx, repoRef, emptyProjects, versionEnd, snapshotEnd, commit, commitTimestampEnd, currentSnapshotStart); err != nil {
		return err
	}
	if err := s.storage.CloseProjects(ctx, repoRef, emptyProjects, versionEnd, snapshotEnd, commitTimestampEnd, currentSnapshotStart); err != nil {
		return err
	}
	return nil
}

// previousLineageEnds returns the prior semver and snapshot interval ends for one artifact lineage.
func (s *Service) previousLineageEnds(ctx context.Context, repoRef core.ArtifactRef, currentSnapshotStart int64, currentVersionStart int64) (int64, int64, error) {
	if s == nil {
		return 0, 0, fmt.Errorf("service is nil")
	}
	snapshotEnd, err := s.storage.PreviousSnapshot(ctx, repoRef, currentSnapshotStart)
	if err != nil {
		return 0, 0, err
	}
	if snapshotEnd <= 0 {
		return 0, 0, nil
	}
	versionEnd, err := s.previousVersionForCurrent(ctx, repoRef, currentVersionStart)
	if err != nil {
		return 0, 0, err
	}
	return versionEnd, snapshotEnd, nil
}

// previousVersionForCurrent resolves the nearest lower semver ordinal for one current version.
//
// Historical backfills intentionally skip semver closure when a later version ordinal is
// already recorded in metadata. Snapshot closure still happens, but version intervals are
// left untouched rather than corrupting newer rows with an older semantic boundary.
func (s *Service) previousVersionForCurrent(ctx context.Context, repoRef core.ArtifactRef, currentVersionStart int64) (int64, error) {
	if s == nil {
		return 0, fmt.Errorf("service is nil")
	}
	if currentVersionStart <= 0 {
		return 0, nil
	}
	metadata, _, err := s.storage.LoadArtifactMetadata(ctx, repoRef)
	if err != nil {
		return 0, err
	}
	var previous int64
	var maxSeen int64
	for _, descriptor := range metadata.SnapshotDescriptors {
		version := descriptor.VersionInt
		if version <= 0 {
			continue
		}
		if version > maxSeen {
			maxSeen = version
		}
		if version < currentVersionStart && version > previous {
			previous = version
		}
	}
	if maxSeen > currentVersionStart {
		return 0, nil
	}
	return previous, nil
}

// BuildBatch builds a structural batch without persisting it.
func (s *Service) BuildBatch(ctx context.Context, req Request) (core.StructuralBatch, error) {
	if s == nil {
		return core.StructuralBatch{}, fmt.Errorf("service is nil")
	}
	if len(req.FilePaths) == 0 {
		return core.StructuralBatch{}, nil
	}

	target := buildTarget{
		GOOS:             req.TargetGOOS,
		GOARCH:           req.TargetGOARCH,
		Tags:             req.BuildTags,
		DisableWorkspace: req.DisableWorkspace,
	}
	files, _, _, pkgInfoByURI, typeIndex, err := s.expandFileSet(ctx, req.FilePaths, target)
	if err != nil {
		return core.StructuralBatch{}, err
	}

	lspResolver, err := resolve.NewResolver(s.lsp, s.parser)
	if err != nil {
		return core.StructuralBatch{}, fmt.Errorf("resolver: %w", err)
	}
	resolver := newCompositeResolver(typeIndex, lspResolver, inactiveCustomTaggedFileURIs(files, typeIndex, target))

	pkgByURI := make(map[string]golang.PackageInfo, len(files))
	projects := make(map[string]core.Project)
	packages := make(map[string]core.Package)
	packageGoVersion := make(map[string]string)

	for _, file := range files {
		fileIsTestFile := golang.IsTestFile(file.Path)
		fileIsTestPackage := golang.IsTestPackage(file.PackageName)
		projectDoc := file.DocComment
		if fileIsTestFile {
			projectDoc = ""
		}
		packageDoc := file.DocComment
		if fileIsTestFile && !fileIsTestPackage {
			packageDoc = ""
		}
		pkgInfo, ok := pkgInfoByURI[file.URI]
		if !ok || strings.TrimSpace(pkgInfo.ImportPath) == "" {
			pkgInfo, err = s.lsp.PackageInfo(ctx, file.URI)
			if err != nil {
				return core.StructuralBatch{}, fmt.Errorf("package info: %w", err)
			}
		}
		pkgByURI[file.URI] = pkgInfo

		projectKey := projectKeyForPackage(req.ArtifactRef, pkgInfo)
		projectID := projectIDForPackage(projectKey)
		projectDocstring := projectDocstring(pkgInfo, projectKey, projectDoc)
		if _, ok := projects[projectID]; !ok {
			projects[projectID] = core.Project{
				ID:           projectID,
				SourceID:     req.SourceID,
				SourceKind:   req.SourceKind,
				ArtifactRef:  req.ArtifactRef,
				ArtifactKind: req.ArtifactKind,
				Language:     req.Language,
				CodeUnitKind: core.CodeUnitKindProject,
				Version:      req.Version,
				Snapshot:     req.Snapshot,
				RunID:        req.RunID,
				TailSymbol:   core.TailSymbolForID(projectID),
				GoVersion:    pkgInfo.GoVersion,
				Docstring:    projectDocstring,
			}
		} else if projectDocstring != "" {
			project := projects[projectID]
			if project.Docstring == "" || isProjectRootPackage(pkgInfo, projectKey) {
				project.Docstring = projectDocstring
				projects[projectID] = project
			}
		}

		testPkg := fileIsTestPackage
		if existing, ok := packages[pkgInfo.ImportPath]; ok {
			existing.IsTest = existing.IsTest || testPkg
			existing.Build = mergeBuildLabels(existing.Build, file.Build)
			if existing.Docstring == "" && packageDoc != "" {
				existing.Docstring = packageDoc
			}
			packages[pkgInfo.ImportPath] = existing
		} else {
			packages[pkgInfo.ImportPath] = core.Package{
				ID:           pkgInfo.ImportPath,
				ParentID:     projectID,
				SourceID:     req.SourceID,
				SourceKind:   req.SourceKind,
				ArtifactRef:  req.ArtifactRef,
				ArtifactKind: req.ArtifactKind,
				Language:     req.Language,
				CodeUnitKind: core.CodeUnitKindPackage,
				Version:      req.Version,
				Snapshot:     req.Snapshot,
				RunID:        req.RunID,
				Build:        file.Build,
				TailSymbol:   core.TailSymbolForID(pkgInfo.ImportPath),
				GoVersion:    pkgInfo.GoVersion,
				Internal:     golang.IsInternalImport(pkgInfo.ImportPath),
				IsTest:       testPkg,
				ModulePath:   pkgInfo.ModulePath,
				Docstring:    packageDoc,
			}
		}
		if pkgInfo.GoVersion != "" && packageGoVersion[pkgInfo.ImportPath] == "" {
			packageGoVersion[pkgInfo.ImportPath] = pkgInfo.GoVersion
		}
	}

	cache := newFileCache(s.parser, s.lsp, files, pkgByURI)
	moduleVersions, err := loadModuleVersions(files)
	if err != nil {
		return core.StructuralBatch{}, err
	}

	localTypeIndex := make(map[string]map[string]string)
	for _, file := range files {
		pkgInfo := pkgByURI[file.URI]
		for _, decl := range file.Decls {
			if !isTypeDeclKind(decl.Kind) {
				continue
			}
			id := golang.BuildID(pkgInfo.ImportPath, golang.Definition{Name: decl.Name})
			if localTypeIndex[pkgInfo.ImportPath] == nil {
				localTypeIndex[pkgInfo.ImportPath] = make(map[string]string)
			}
			localTypeIndex[pkgInfo.ImportPath][decl.Name] = id
		}
	}

	blocks := make(map[string]core.Block)
	blockPackages := make(map[string]string)
	containsEdges := make(map[string]core.ContainsEdge)
	dependencyEdges := make(map[string]core.DependencyEdge)
	definesValueEdges := make(map[string]core.DefinesValueEdge)
	projectRelations := make(map[string]map[string]map[core.DependencyRelation]struct{})
	packageDependencies := make(map[string]core.PackageDependencyEdge)
	declTargets := make([]declTarget, 0)
	for _, pkg := range packages {
		addContains(containsEdges, pkg.ParentID, pkg.ID)
	}
	for _, file := range files {
		pkgInfo := pkgByURI[file.URI]
		pkg := packages[pkgInfo.ImportPath]
		moduleDeps := moduleVersions[pkg.ModulePath]
		storedFilePath, err := normalizeStoredFilePath(req.RootDir, file.Path)
		if err != nil {
			return core.StructuralBatch{}, err
		}
		fileImports := make(map[string]struct{})
		for _, imp := range file.Imports {
			importPath := strings.TrimSpace(imp.Path)
			if importPath == "" {
				continue
			}
			fileImports[importPath] = struct{}{}
			if classifyImportPath(importPath, pkg.ModulePath) == importStdlib {
				continue
			}
			moduleVersion := ""
			if version, ok := moduleVersionForImport(importPath, moduleDeps); ok {
				moduleVersion = version
			}
			addPackageDependency(packageDependencies, pkg.ID, importPath, moduleVersion)
		}
		for _, decl := range file.Decls {
			def := golang.Definition{Name: decl.Name, Receiver: decl.Receiver}
			id := golang.BuildID(pkgInfo.ImportPath, def)
			if _, exists := blocks[id]; exists {
				continue
			}
			parentID := pkg.ID
			receiverID := ""
			if decl.Receiver != "" {
				receiverID, err = resolveReceiverTypeID(ctx, resolver, file.URI, decl, pkgInfo, localTypeIndex[pkgInfo.ImportPath])
				if err != nil {
					return core.StructuralBatch{}, err
				}
				if receiverID == "" {
					receiverID = golang.BuildID(pkgInfo.ImportPath, golang.Definition{Name: decl.Receiver})
				}
				parentID = receiverID
			}

			isTest := golang.IsTestFile(file.Path) || golang.IsTestPackage(file.PackageName)
			if decl.Kind == core.BlockKindFunc || decl.Kind == core.BlockKindGenericFunc {
				isTest = isTest || golang.IsTestEntrypoint(decl.Name)
			}

			block := core.Block{
				ID:             id,
				ParentID:       parentID,
				SourceID:       req.SourceID,
				SourceKind:     req.SourceKind,
				ArtifactRef:    req.ArtifactRef,
				ArtifactKind:   req.ArtifactKind,
				Language:       req.Language,
				CodeUnitKind:   decl.Kind.CodeUnitKind(),
				Version:        req.Version,
				Snapshot:       req.Snapshot,
				RunID:          req.RunID,
				TailSymbol:     core.TailSymbolForID(id),
				Kind:           decl.Kind,
				Visibility:     golang.VisibilityForName(decl.Name),
				FilePath:       storedFilePath,
				ReceiverTypeID: receiverID,
				Internal:       pkg.Internal,
				Build:          file.Build,
				IsTest:         isTest,
				Content:        contentForDecl(file, decl),
				Docstring:      decl.Doc,
			}
			blocks[id] = block
			blockPackages[id] = pkg.ID

			if decl.Receiver != "" {
				addContains(containsEdges, receiverID, id)
				addDependencyEdge(dependencyEdges, id, receiverID, decl.ReceiverRange.Start)
				addDependencyRelation(projectRelations, id, receiverID, core.RelationUsesType)
			} else {
				addContains(containsEdges, pkg.ID, id)
			}

			declTargets = append(declTargets, declTarget{
				FileURI: file.URI,
				Decl:    decl,
				BlockID: id,
				PkgInfo: pkgInfo,
			})
		}
	}

	if err := collectDefinesValueEdges(ctx, resolver, cache, files, pkgByURI, blocks, definesValueEdges); err != nil {
		return core.StructuralBatch{}, err
	}
	for _, edge := range definesValueEdges {
		fromID := strings.TrimSpace(edge.FromID)
		if fromID == "" {
			continue
		}
		block, ok := blocks[fromID]
		if !ok {
			continue
		}
		block.DefinesValueOfID = strings.TrimSpace(edge.ToID)
		blocks[fromID] = block
	}

	externalRelations, externalDocs, err := buildExternalMetadata(ctx, resolver, cache, typeIndex, moduleVersions, declTargets)
	if err != nil {
		return core.StructuralBatch{}, err
	}
	if err := buildProjectDependencyMetadata(ctx, resolver, cache, typeIndex, moduleVersions, declTargets, dependencyEdges, projectRelations); err != nil {
		return core.StructuralBatch{}, err
	}

	assignDependencyMetadata(blocks, dependencyEdges, projectRelations, externalRelations, blockPackages, packages, moduleVersions, packageGoVersion)
	assignContainsMetadata(projects, packages, blocks, containsEdges)
	assignPackageDependencyMetadata(packages, packageDependencies)
	assignExternalDocs(blocks, externalDocs)
	assignSCCAndLevels(blocks, dependencyEdges, req.ArtifactRef, req.Snapshot.Start)
	assignSummaryContextMetadata(projects, packages, blocks)
	logSummaryContextSelections(s.logger, req.ArtifactRef, req.RunID, projects, packages, blocks)

	batch := core.StructuralBatch{
		Projects:            mapValues(projects),
		Packages:            mapValues(packages),
		Blocks:              mapValues(blocks),
		ContainsEdges:       mapValues(containsEdges),
		BlockDependencies:   mapValues(dependencyEdges),
		DefinesValueEdges:   mapValues(definesValueEdges),
		PackageDependencies: mapValues(packageDependencies),
	}
	return batch, nil
}

// ensureLogger returns a no-op logger when structural ingest was constructed without one.
func ensureLogger(logger ports.Logger) ports.Logger {
	if logger != nil {
		return logger
	}
	return &noopLogger{}
}

// noopLogger implements ports.Logger without emitting logs.
type noopLogger struct{}

// Debug discards debug logs.
func (n *noopLogger) Debug(string, ...any) {}

// Info discards info logs.
func (n *noopLogger) Info(string, ...any) {}

// Warn discards warning logs.
func (n *noopLogger) Warn(string, ...any) {}

// Error discards error logs.
func (n *noopLogger) Error(string, ...any) {}

// With returns the same no-op logger.
func (n *noopLogger) With(...any) ports.Logger { return n }

// SetLevel ignores log-level changes.
func (n *noopLogger) SetLevel(ports.LogLevel) {}

// SetReportTimestamp ignores timestamp configuration.
func (n *noopLogger) SetReportTimestamp(bool) {}

// SetReportCaller ignores caller configuration.
func (n *noopLogger) SetReportCaller(bool) {}

// SetTimeFormat ignores time format configuration.
func (n *noopLogger) SetTimeFormat(string) {}

// SetPrefix ignores prefix configuration.
func (n *noopLogger) SetPrefix(string) {}

// projectKeyForPackage determines the stable project key for a package.
func projectKeyForPackage(repoRef core.ArtifactRef, info golang.PackageInfo) string {
	if strings.TrimSpace(info.ModulePath) != "" {
		return info.ModulePath
	}
	if strings.TrimSpace(repoRef.ArtifactID) != "" {
		return repoRef.ArtifactID
	}
	return info.ImportPath
}

// projectIDForPackage returns the namespaced project ID for a project key.
func projectIDForPackage(projectKey string) string {
	projectKey = strings.TrimSpace(projectKey)
	if projectKey == "" {
		return ""
	}
	return "project:" + projectKey
}

// projectDocstring selects a package doc comment for the project when appropriate.
func projectDocstring(info golang.PackageInfo, projectKey string, docstring string) string {
	if strings.TrimSpace(docstring) == "" {
		return ""
	}
	if !isProjectRootPackage(info, projectKey) {
		return ""
	}
	if !isProjectIdentityPackage(info, projectKey) {
		return ""
	}
	return docstring
}

// isProjectRootPackage reports whether the package is rooted at the project ID.
func isProjectRootPackage(info golang.PackageInfo, projectKey string) bool {
	if strings.TrimSpace(projectKey) == "" {
		return false
	}
	if info.ImportPath == projectKey {
		return true
	}
	return info.ModulePath != "" && info.ModulePath == projectKey && info.ImportPath == info.ModulePath
}

// isProjectIdentityPackage reports whether the package name plausibly represents the project itself.
func isProjectIdentityPackage(info golang.PackageInfo, projectKey string) bool {
	name := normalizeProjectIdentityToken(info.Name)
	if name == "" {
		return false
	}
	if name == "main" {
		return true
	}
	base := normalizeProjectIdentityToken(projectKeyBaseSegment(projectKey))
	if base == "" || base == "." || base == "/" {
		return false
	}
	return name == base
}

// projectKeyBaseSegment returns the last non-semantic-import-version path segment for identity checks.
func projectKeyBaseSegment(projectKey string) string {
	projectKey = strings.TrimSpace(projectKey)
	if projectKey == "" {
		return ""
	}
	base := strings.TrimSpace(path.Base(projectKey))
	if !looksLikeSemanticImportVersion(base) {
		return base
	}
	parent := strings.TrimSpace(path.Base(path.Dir(projectKey)))
	if parent == "." || parent == "/" {
		return base
	}
	return parent
}

// looksLikeSemanticImportVersion reports whether one path segment is a Go semantic import version suffix.
func looksLikeSemanticImportVersion(segment string) bool {
	segment = strings.TrimSpace(strings.ToLower(segment))
	if len(segment) < 2 || segment[0] != 'v' {
		return false
	}
	for _, r := range segment[1:] {
		if r < '0' || r > '9' {
			return false
		}
	}
	return true
}

// normalizeProjectIdentityToken collapses common package/module naming differences for identity checks.
func normalizeProjectIdentityToken(value string) string {
	value = strings.ToLower(strings.TrimSpace(value))
	if value == "" {
		return ""
	}
	replacer := strings.NewReplacer("-", "", "_", "", ".", "")
	return replacer.Replace(value)
}

// isTypeDeclKind reports whether a block kind represents a named type.
func isTypeDeclKind(kind core.BlockKind) bool {
	switch kind {
	case core.BlockKindStruct, core.BlockKindInterface, core.BlockKindTypeAlias, core.BlockKindGenericType:
		return true
	default:
		return false
	}
}

// addContains adds a contains edge when both IDs are set.
func addContains(edges map[string]core.ContainsEdge, parentID, childID string) {
	if parentID == "" || childID == "" {
		return
	}
	key := parentID + "->" + childID
	if _, ok := edges[key]; ok {
		return
	}
	edges[key] = core.ContainsEdge{ParentID: parentID, ChildID: childID}
}

// mapValues returns the values of a map as a slice.
func mapValues[T any](m map[string]T) []T {
	values := make([]T, 0, len(m))
	for _, value := range m {
		values = append(values, value)
	}
	return values
}

// declTarget tracks a declaration that should be resolved for references.
type declTarget struct {
	FileURI string
	Decl    golang.Decl
	BlockID string
	PkgInfo golang.PackageInfo
}

// fileCache lazily parses and caches Go source metadata by URI.
type fileCache struct {
	parser   ports.ParserPort
	lsp      ports.LSPPort
	files    map[string]golang.File
	packages map[string]golang.PackageInfo
	asts     map[string]*golang.ASTFile
	docs     map[string]string
	stdlib   map[string]map[string]string // stdlib caches stdlib docs keyed by import path plus Go version.
}

// newFileCache seeds a file cache from pre-parsed files and package info.
func newFileCache(parser ports.ParserPort, lsp ports.LSPPort, files []golang.File, pkgs map[string]golang.PackageInfo) *fileCache {
	byURI := make(map[string]golang.File, len(files))
	for _, file := range files {
		byURI[file.URI] = file
	}
	byPkg := make(map[string]golang.PackageInfo, len(pkgs))
	for uri, pkg := range pkgs {
		byPkg[uri] = pkg
	}
	return &fileCache{
		parser:   parser,
		lsp:      lsp,
		files:    byURI,
		packages: byPkg,
		asts:     make(map[string]*golang.ASTFile),
		docs:     make(map[string]string),
		stdlib:   make(map[string]map[string]string),
	}
}

// File returns the cached file or parses it if missing.
func (c *fileCache) File(ctx context.Context, uri string) (golang.File, error) {
	if c == nil {
		return golang.File{}, fmt.Errorf("file cache is nil")
	}
	if file, ok := c.files[uri]; ok {
		return file, nil
	}
	path, err := golang.PathFromURI(uri)
	if err != nil {
		return golang.File{}, fmt.Errorf("path from uri: %w", err)
	}
	parsed, err := c.parser.ParseFiles(ctx, []string{path})
	if err != nil {
		return golang.File{}, fmt.Errorf("parse file: %w", err)
	}
	if len(parsed) == 0 {
		return golang.File{}, fmt.Errorf("parse file: no results")
	}
	c.files[uri] = parsed[0]
	return parsed[0], nil
}

// PackageInfo returns package metadata for the file URI, caching results.
func (c *fileCache) PackageInfo(ctx context.Context, uri string) (golang.PackageInfo, error) {
	if c == nil {
		return golang.PackageInfo{}, fmt.Errorf("file cache is nil")
	}
	if pkg, ok := c.packages[uri]; ok {
		return pkg, nil
	}
	pkg, err := c.lsp.PackageInfo(ctx, uri)
	if err != nil {
		return golang.PackageInfo{}, fmt.Errorf("package info: %w", err)
	}
	c.packages[uri] = pkg
	return pkg, nil
}

// AST returns the parsed AST for a file, caching the result by URI.
func (c *fileCache) AST(ctx context.Context, uri string) (*golang.ASTFile, error) {
	if c == nil {
		return nil, fmt.Errorf("file cache is nil")
	}
	if astFile, ok := c.asts[uri]; ok {
		return astFile, nil
	}
	path, err := golang.PathFromURI(uri)
	if err != nil {
		return nil, fmt.Errorf("path from uri: %w", err)
	}
	source, err := os.ReadFile(path)
	if err != nil {
		return nil, fmt.Errorf("read source: %w", err)
	}
	astFile, err := golang.ParseAST(path, source)
	if err != nil {
		return nil, err
	}
	c.asts[uri] = astFile
	return astFile, nil
}

// DeclAt resolves the declaration containing the given position.
func (c *fileCache) DeclAt(ctx context.Context, uri string, pos golang.Position) (golang.Decl, golang.PackageInfo, bool, error) {
	if c == nil {
		return golang.Decl{}, golang.PackageInfo{}, false, fmt.Errorf("file cache is nil")
	}
	file, err := c.File(ctx, uri)
	if err != nil {
		return golang.Decl{}, golang.PackageInfo{}, false, err
	}
	decl, ok := golang.FindDeclAt([]golang.File{file}, uri, pos)
	if !ok {
		return golang.Decl{}, golang.PackageInfo{}, false, nil
	}
	pkg, err := c.PackageInfo(ctx, uri)
	if err != nil {
		return golang.Decl{}, golang.PackageInfo{}, false, err
	}
	return decl, pkg, true, nil
}

// ExternalDoc returns cached LSP hover documentation for a dependency symbol.
func (c *fileCache) ExternalDoc(ctx context.Context, uri string, pos golang.Position, cacheKey string) (string, error) {
	if c == nil {
		return "", fmt.Errorf("file cache is nil")
	}
	key := strings.TrimSpace(cacheKey)
	if key != "" {
		if doc, ok := c.docs[key]; ok {
			return doc, nil
		}
	}
	doc, err := c.lsp.Doc(ctx, uri, pos)
	if err != nil {
		return "", err
	}
	doc = strings.TrimSpace(doc)
	if key != "" && doc != "" {
		c.docs[key] = doc
	}
	return doc, nil
}

// StdlibDoc returns cached documentation for a stdlib dependency symbol.
func (c *fileCache) StdlibDoc(importPath string, docKey string, goVersion string) string {
	if c == nil {
		return ""
	}
	importPath = strings.TrimSpace(importPath)
	docKey = strings.TrimSpace(docKey)
	if importPath == "" || docKey == "" {
		return ""
	}
	cacheKey := strings.TrimSpace(importPath + "@" + goVersion)
	if docs, ok := c.stdlib[cacheKey]; ok {
		return strings.TrimSpace(docs[docKey])
	}
	docs, err := loadStdlibDocs(importPath, goVersion)
	if err != nil {
		c.stdlib[cacheKey] = map[string]string{}
		return ""
	}
	c.stdlib[cacheKey] = docs
	for key, doc := range docs {
		doc = strings.TrimSpace(doc)
		if doc == "" {
			continue
		}
		if _, ok := c.docs[key]; !ok {
			c.docs[key] = doc
		}
	}
	return strings.TrimSpace(docs[docKey])
}

// resolveReceiverTypeID resolves a method receiver to its fully qualified ID.
func resolveReceiverTypeID(ctx context.Context, resolver definitionResolver, fileURI string, decl golang.Decl, pkgInfo golang.PackageInfo, typeIndex map[string]string) (string, error) {
	if decl.Receiver == "" {
		return "", nil
	}
	if resolver != nil && !isZeroRange(decl.ReceiverRange) {
		def, pkg, err := resolver.ResolveDefinition(ctx, fileURI, decl.ReceiverRange.Start)
		if err != nil {
			return "", fmt.Errorf("resolve receiver type: %w", err)
		}
		if def.Name != "" {
			if pkg.ImportPath == "" {
				pkg = pkgInfo
			}
			return golang.BuildID(pkg.ImportPath, def), nil
		}
	}
	if typeIndex != nil {
		if id := typeIndex[decl.Receiver]; id != "" {
			return id, nil
		}
	}
	return "", nil
}

// isZeroRange reports whether the range contains no location data.
func isZeroRange(rng golang.Range) bool {
	return rng.Start.Line == 0 && rng.Start.Column == 0 && rng.End.Line == 0 && rng.End.Column == 0
}

// mergeBuildLabels unions build label slices for package aggregation.
func mergeBuildLabels(a, b core.BuildLabels) core.BuildLabels {
	return core.BuildLabels{
		Goos:   mergeStrings(a.Goos, b.Goos),
		Goarch: mergeStrings(a.Goarch, b.Goarch),
		Tags:   mergeStrings(a.Tags, b.Tags),
	}
}

// mergeStrings returns a sorted union of the provided slices.
func mergeStrings(values ...[]string) []string {
	seen := make(map[string]struct{})
	for _, slice := range values {
		for _, value := range slice {
			if value == "" {
				continue
			}
			seen[value] = struct{}{}
		}
	}
	merged := make([]string, 0, len(seen))
	for value := range seen {
		merged = append(merged, value)
	}
	sort.Strings(merged)
	return merged
}

// addDependencyEdge adds a dependency edge if both endpoints are set.
func addDependencyEdge(edges map[string]core.DependencyEdge, fromID, toID string, pos golang.Position) {
	if fromID == "" || toID == "" {
		return
	}
	key := fromID + "->" + toID
	if existing, ok := edges[key]; ok {
		if existing.Line == 0 && pos.Line >= 0 {
			existing.Line = pos.Line + 1
			existing.Column = pos.Column + 1
			edges[key] = existing
		}
		return
	}
	edges[key] = core.DependencyEdge{
		FromID: fromID,
		ToID:   toID,
		Line:   pos.Line + 1,
		Column: pos.Column + 1,
	}
}

// addDependencyRelation records a relation for the given source and target.
func addDependencyRelation(relations map[string]map[string]map[core.DependencyRelation]struct{}, fromID, toID string, relation core.DependencyRelation) {
	if fromID == "" || toID == "" || relation == "" {
		return
	}
	if relations[fromID] == nil {
		relations[fromID] = make(map[string]map[core.DependencyRelation]struct{})
	}
	if relations[fromID][toID] == nil {
		relations[fromID][toID] = make(map[core.DependencyRelation]struct{})
	}
	relations[fromID][toID][relation] = struct{}{}
}

// buildProjectDependencyMetadata derives declaration-local same-project dependency edges and relations.
func buildProjectDependencyMetadata(
	ctx context.Context,
	resolver definitionResolver,
	cache *fileCache,
	index *typeIndex,
	moduleVersions map[string]map[string]string,
	targets []declTarget,
	edges map[string]core.DependencyEdge,
	relations map[string]map[string]map[core.DependencyRelation]struct{},
) error {
	if resolver == nil {
		return fmt.Errorf("resolver is nil")
	}
	if cache == nil {
		return fmt.Errorf("file cache is nil")
	}
	if index == nil {
		return fmt.Errorf("type index is nil")
	}
	targetsByURI := groupDeclTargetsByURI(targets)
	for fileURI, fileTargets := range targetsByURI {
		astFile, err := cache.AST(ctx, fileURI)
		if err != nil {
			return err
		}
		uses := projectDependencyUses(astFile, index, fileURI, fileTargets)
		if len(uses) == 0 {
			continue
		}
		for _, use := range uses {
			target, ok := declTargetAtPosition(fileTargets, use.Position)
			if !ok {
				continue
			}
			moduleDeps := moduleVersions[target.PkgInfo.ModulePath]
			importPath := importPathForObject(use.Object)
			if use.Object != nil && classifyImportPathWithModuleDeps(importPath, target.PkgInfo.ModulePath, moduleDeps) != importProject {
				continue
			}
			def, defPkg, err := resolver.ResolveDefinition(ctx, target.FileURI, use.Position)
			if err != nil {
				return err
			}
			if resolved := strings.TrimSpace(def.PackageImportPath); resolved != "" {
				importPath = resolved
			}
			if resolved := strings.TrimSpace(defPkg.ImportPath); resolved != "" {
				importPath = resolved
			}
			if classifyImportPathWithModuleDeps(importPath, target.PkgInfo.ModulePath, moduleDeps) != importProject {
				continue
			}
			ownerDecl, ownerPkg, ok, err := declarationOwnerForDefinition(ctx, cache, def, defPkg)
			if err != nil {
				return err
			}
			if !ok || strings.TrimSpace(ownerDecl.Name) == "" {
				continue
			}
			if strings.TrimSpace(ownerPkg.ImportPath) == "" {
				ownerPkg = defPkg
			}
			if strings.TrimSpace(ownerPkg.ImportPath) == "" {
				continue
			}
			toID := golang.BuildID(ownerPkg.ImportPath, golang.Definition{Name: ownerDecl.Name, Receiver: ownerDecl.Receiver})
			if toID == "" || toID == target.BlockID {
				continue
			}
			relation := projectDependencyRelation(astFile, use, ownerDecl.Kind)
			addDependencyEdge(edges, target.BlockID, toID, use.Position)
			addDependencyRelation(relations, target.BlockID, toID, relation)
		}
	}
	return nil
}

// projectDependencyUses returns declaration-local typed uses when available and falls back to AST identifiers only for inactive files.
func projectDependencyUses(astFile *golang.ASTFile, index *typeIndex, fileURI string, targets []declTarget) []objectUse {
	if index != nil {
		uses := index.ObjectUses(fileURI)
		if len(uses) > 0 {
			return uses
		}
		path, err := golang.PathFromURI(fileURI)
		if err == nil && index.IsActivePath(path) {
			return nil
		}
	}
	if len(targets) == 0 {
		return nil
	}
	var uses []objectUse
	for _, pos := range astIdentifierPositions(astFile) {
		if _, ok := declTargetAtPosition(targets, pos); !ok {
			continue
		}
		uses = append(uses, objectUse{Position: pos})
	}
	return uses
}

// astIdentifierPositions returns distinct identifier positions from one AST file.
func astIdentifierPositions(astFile *golang.ASTFile) []golang.Position {
	if astFile == nil || astFile.File == nil || astFile.Fset == nil {
		return nil
	}
	seen := make(map[golang.Position]struct{})
	var positions []golang.Position
	ast.Inspect(astFile.File, func(node ast.Node) bool {
		ident, ok := node.(*ast.Ident)
		if !ok || ident == nil {
			return true
		}
		pos, ok := positionForToken(astFile.Fset, ident.Pos())
		if !ok {
			return true
		}
		if _, ok := seen[pos]; ok {
			return true
		}
		seen[pos] = struct{}{}
		positions = append(positions, pos)
		return true
	})
	return positions
}

// declarationOwnerForDefinition resolves one definition back to its owning top-level declaration.
func declarationOwnerForDefinition(ctx context.Context, cache *fileCache, def golang.Definition, fallbackPkg golang.PackageInfo) (golang.Decl, golang.PackageInfo, bool, error) {
	if cache == nil {
		return golang.Decl{}, golang.PackageInfo{}, false, fmt.Errorf("file cache is nil")
	}
	decl, pkg, ok, err := cache.DeclAt(ctx, def.URI, def.Position)
	if err != nil {
		return golang.Decl{}, golang.PackageInfo{}, false, err
	}
	if ok {
		return decl, pkg, true, nil
	}
	file, err := cache.File(ctx, def.URI)
	if err != nil {
		return golang.Decl{}, golang.PackageInfo{}, false, err
	}
	decl, ok = findDeclByName(file, def)
	if !ok {
		return golang.Decl{}, golang.PackageInfo{}, false, nil
	}
	if strings.TrimSpace(fallbackPkg.ImportPath) == "" {
		pkgInfo, err := cache.PackageInfo(ctx, def.URI)
		if err != nil {
			return golang.Decl{}, golang.PackageInfo{}, false, err
		}
		fallbackPkg = pkgInfo
	}
	return decl, fallbackPkg, true, nil
}

// projectDependencyRelation classifies one declaration-local same-project dependency relation.
func projectDependencyRelation(astFile *golang.ASTFile, use objectUse, ownerKind core.BlockKind) core.DependencyRelation {
	relation := golang.DefaultRelationForKind(ownerKind)
	if rel, ok := golang.RelationForUsage(astFile, use.Position, ownerKind); ok {
		relation = rel
	}
	if isTypeDeclKind(ownerKind) && relation == core.RelationConverts {
		if _, ok := use.Object.(*types.Func); ok {
			return core.RelationCalls
		}
	}
	return relation
}

// collectDefinesValueEdges gathers explicit type annotations for const/var declarations.
func collectDefinesValueEdges(ctx context.Context, resolver definitionResolver, cache *fileCache, files []golang.File, pkgByURI map[string]golang.PackageInfo, blocks map[string]core.Block, edges map[string]core.DefinesValueEdge) error {
	if resolver == nil {
		return fmt.Errorf("resolver is nil")
	}
	if cache == nil {
		return fmt.Errorf("file cache is nil")
	}
	for _, file := range files {
		astFile, err := cache.AST(ctx, file.URI)
		if err != nil {
			return err
		}
		pkgInfo, ok := pkgByURI[file.URI]
		if !ok || strings.TrimSpace(pkgInfo.ImportPath) == "" {
			continue
		}
		for _, decl := range astFile.File.Decls {
			genDecl, ok := decl.(*ast.GenDecl)
			if !ok {
				continue
			}
			if genDecl.Tok != token.CONST && genDecl.Tok != token.VAR {
				continue
			}
			for _, spec := range genDecl.Specs {
				valueSpec, ok := spec.(*ast.ValueSpec)
				if !ok || valueSpec.Type == nil {
					continue
				}
				typePos, ok := namedTypePosition(astFile, valueSpec.Type)
				if !ok {
					continue
				}
				def, defPkg, err := resolver.ResolveDefinition(ctx, file.URI, typePos)
				if err != nil {
					return err
				}
				if def.Name == "" {
					continue
				}
				if defPkg.ImportPath == "" {
					defPkg = pkgInfo
				}
				typeID := golang.BuildID(defPkg.ImportPath, def)
				typeBlock, ok := blocks[typeID]
				if !ok || !isTypeDeclKind(typeBlock.Kind) {
					continue
				}
				for _, name := range valueSpec.Names {
					if name == nil || name.Name == "" || name.Name == "_" {
						continue
					}
					fromID := golang.BuildID(pkgInfo.ImportPath, golang.Definition{Name: name.Name})
					if _, ok := blocks[fromID]; !ok {
						continue
					}
					addDefinesValueEdge(edges, fromID, typeID)
				}
			}
		}
	}
	return nil
}

// namedTypePosition resolves the position of a named type within a type expression.
func namedTypePosition(astFile *golang.ASTFile, expr ast.Expr) (golang.Position, bool) {
	if astFile == nil || astFile.Fset == nil || expr == nil {
		return golang.Position{}, false
	}
	pos := namedTypeTokenPos(expr)
	if pos == token.NoPos {
		return golang.Position{}, false
	}
	return positionForToken(astFile.Fset, pos)
}

// namedTypeTokenPos finds the token position for a named type expression.
func namedTypeTokenPos(expr ast.Expr) token.Pos {
	switch value := expr.(type) {
	case *ast.Ident:
		return value.Pos()
	case *ast.SelectorExpr:
		if value.Sel != nil {
			return value.Sel.Pos()
		}
	case *ast.StarExpr:
		return namedTypeTokenPos(value.X)
	case *ast.IndexExpr:
		return namedTypeTokenPos(value.X)
	case *ast.IndexListExpr:
		return namedTypeTokenPos(value.X)
	case *ast.ParenExpr:
		return namedTypeTokenPos(value.X)
	}
	return token.NoPos
}

// positionForToken converts a token position into a 0-based line/column pair.
func positionForToken(fset *token.FileSet, pos token.Pos) (golang.Position, bool) {
	if fset == nil || pos == token.NoPos {
		return golang.Position{}, false
	}
	filePos := fset.Position(pos)
	if !filePos.IsValid() {
		return golang.Position{}, false
	}
	line := filePos.Line - 1
	column := filePos.Column - 1
	if line < 0 || column < 0 {
		return golang.Position{}, false
	}
	return golang.Position{Line: line, Column: column}, true
}

// addDefinesValueEdge records an explicit type annotation edge for a const/var.
func addDefinesValueEdge(edges map[string]core.DefinesValueEdge, fromID string, toID string) {
	if fromID == "" || toID == "" {
		return
	}
	key := fromID + "->" + toID
	if _, ok := edges[key]; ok {
		return
	}
	edges[key] = core.DefinesValueEdge{FromID: fromID, ToID: toID}
}

// contentForDecl extracts the source span for a declaration.
func contentForDecl(file golang.File, decl golang.Decl) string {
	if len(file.Source) == 0 {
		return ""
	}
	span, ok := golang.BytesForRange(file.Source, decl.SpanRange)
	if !ok {
		return ""
	}
	content := string(span)
	prefix := declarationContentPrefix(decl.Kind)
	if prefix == "" {
		return content
	}
	trimmed := strings.TrimSpace(content)
	if strings.HasPrefix(trimmed, strings.TrimSpace(prefix)) {
		return content
	}
	return prefix + strings.TrimLeftFunc(content, unicode.IsSpace)
}

// declarationContentPrefix returns the Go declaration keyword excluded from structural spans for some block kinds.
func declarationContentPrefix(kind core.BlockKind) string {
	switch kind {
	case core.BlockKindStruct, core.BlockKindInterface, core.BlockKindTypeAlias, core.BlockKindGenericType:
		return "type "
	case core.BlockKindConst:
		return "const "
	case core.BlockKindVar:
		return "var "
	default:
		return ""
	}
}

// definitionDocstring loads a doc comment for a resolved definition when available.
func definitionDocstring(ctx context.Context, cache *fileCache, def golang.Definition) string {
	if cache == nil {
		return ""
	}
	uri := strings.TrimSpace(def.URI)
	if uri == "" {
		return ""
	}
	file, err := cache.File(ctx, uri)
	if err != nil {
		return ""
	}
	decl, ok := golang.FindDeclAt([]golang.File{file}, uri, def.Position)
	if !ok {
		decl, ok = findDeclByName(file, def)
		if !ok {
			return ""
		}
	}
	return strings.TrimSpace(decl.Doc)
}

// findDeclByName locates a declaration by name when position matching fails.
func findDeclByName(file golang.File, def golang.Definition) (golang.Decl, bool) {
	if strings.TrimSpace(def.Name) == "" {
		return golang.Decl{}, false
	}
	for _, decl := range file.Decls {
		if decl.Name != def.Name {
			continue
		}
		if def.Receiver != "" && decl.Receiver != def.Receiver {
			continue
		}
		return decl, true
	}
	return golang.Decl{}, false
}

// assignExternalDocs attaches cached external docstrings to blocks by ID.
func assignExternalDocs(blocks map[string]core.Block, docs map[string]map[string]string) {
	if len(docs) == 0 {
		return
	}
	for id, docMap := range docs {
		block, ok := blocks[id]
		if !ok {
			continue
		}
		block.ExternalDocs = docMap
		blocks[id] = block
	}
}

// buildExternalMetadata derives declaration-local external dependency relations and docs per block ID.
func buildExternalMetadata(ctx context.Context, resolver definitionResolver, cache *fileCache, index *typeIndex, moduleVersions map[string]map[string]string, targets []declTarget) (map[string]map[string]map[core.DependencyRelation]struct{}, map[string]map[string]string, error) {
	if resolver == nil {
		return nil, nil, fmt.Errorf("resolver is nil")
	}
	if cache == nil {
		return nil, nil, fmt.Errorf("file cache is nil")
	}
	if index == nil {
		return nil, nil, fmt.Errorf("type index is nil")
	}
	relations := make(map[string]map[string]map[core.DependencyRelation]struct{})
	externalDocs := make(map[string]map[string]string)
	targetsByURI := groupDeclTargetsByURI(targets)
	for fileURI, fileTargets := range targetsByURI {
		uses := index.ObjectUses(fileURI)
		if len(uses) == 0 {
			continue
		}
		astFile, err := cache.AST(ctx, fileURI)
		if err != nil {
			return nil, nil, err
		}
		for _, use := range uses {
			target, ok := declTargetAtPosition(fileTargets, use.Position)
			if !ok {
				continue
			}
			moduleDeps := moduleVersions[target.PkgInfo.ModulePath]
			importPath := importPathForObject(use.Object)
			if importPath == "" {
				continue
			}
			classification := classifyImportPathWithModuleDeps(importPath, target.PkgInfo.ModulePath, moduleDeps)
			switch classification {
			case importProject:
				continue
			case importStdlib, importThirdParty:
			}
			relation, ok := golang.RelationForUsage(astFile, use.Position, target.Decl.Kind)
			if !ok {
				relation = core.RelationUsesType
			}
			addExternalRelation(relations, target.BlockID, importPath, relation)
			if err := maybeAddExternalDoc(ctx, resolver, cache, externalDocs, target, use, importPath, classification); err != nil {
				return nil, nil, err
			}
		}
	}
	return relations, externalDocs, nil
}

// groupDeclTargetsByURI buckets declaration targets by source file for declaration-local semantic scans.
func groupDeclTargetsByURI(targets []declTarget) map[string][]declTarget {
	grouped := make(map[string][]declTarget)
	for _, target := range targets {
		uri := strings.TrimSpace(target.FileURI)
		if uri == "" {
			continue
		}
		grouped[uri] = append(grouped[uri], target)
	}
	return grouped
}

// declTargetAtPosition resolves the declaration target that owns one source position.
func declTargetAtPosition(targets []declTarget, pos golang.Position) (declTarget, bool) {
	for _, target := range targets {
		if positionWithinRange(pos, target.Decl.SpanRange) {
			return target, true
		}
	}
	return declTarget{}, false
}

// positionWithinRange reports whether one source position falls within a declaration span.
func positionWithinRange(pos golang.Position, rng golang.Range) bool {
	if comparePositions(pos, rng.Start) < 0 {
		return false
	}
	return comparePositions(pos, rng.End) <= 0
}

// comparePositions orders two 0-based source positions lexicographically.
func comparePositions(left golang.Position, right golang.Position) int {
	if left.Line != right.Line {
		if left.Line < right.Line {
			return -1
		}
		return 1
	}
	if left.Column < right.Column {
		return -1
	}
	if left.Column > right.Column {
		return 1
	}
	return 0
}

// importPathForObject resolves the effective import path for one type-checked object use.
func importPathForObject(obj types.Object) string {
	switch typed := obj.(type) {
	case *types.PkgName:
		if imported := typed.Imported(); imported != nil {
			return strings.TrimSpace(imported.Path())
		}
	}
	if obj == nil || obj.Pkg() == nil {
		return ""
	}
	return strings.TrimSpace(obj.Pkg().Path())
}

// maybeAddExternalDoc loads and caches one external dependency docstring when available.
func maybeAddExternalDoc(
	ctx context.Context,
	resolver definitionResolver,
	cache *fileCache,
	externalDocs map[string]map[string]string,
	target declTarget,
	use objectUse,
	importPath string,
	classification importClass,
) error {
	def, defPkg, err := resolver.ResolveDefinition(ctx, target.FileURI, use.Position)
	if err != nil {
		return err
	}
	if resolved := strings.TrimSpace(defPkg.ImportPath); resolved != "" {
		importPath = resolved
	}
	if resolved := strings.TrimSpace(def.PackageImportPath); resolved != "" {
		importPath = resolved
	}
	docKey := externalDocKey(importPath, def, objectDocFallbackName(use.Object))
	if docKey == "" {
		return nil
	}
	if existing := externalDocs[target.BlockID]; existing != nil {
		if _, ok := existing[docKey]; ok {
			return nil
		}
	}
	doc := definitionDocstring(ctx, cache, def)
	if doc == "" && classification == importStdlib {
		doc = cache.StdlibDoc(importPath, docKey, target.PkgInfo.GoVersion)
	}
	if doc == "" {
		return nil
	}
	if externalDocs[target.BlockID] == nil {
		externalDocs[target.BlockID] = make(map[string]string)
	}
	externalDocs[target.BlockID][docKey] = doc
	return nil
}

// externalDocKey builds a stable key for an external dependency docstring entry.
func externalDocKey(importPath string, def golang.Definition, fallbackName string) string {
	importPath = strings.TrimSpace(importPath)
	if importPath == "" {
		return ""
	}
	symbol := strings.TrimSpace(golang.BuildSymbol(def))
	if strings.HasSuffix(symbol, ".") {
		symbol = ""
	}
	if symbol == "" {
		symbol = strings.TrimSpace(fallbackName)
	}
	if symbol == "" {
		return importPath
	}
	return golang.BuildID(importPath, golang.Definition{Name: symbol})
}

// objectDocFallbackName returns one stable fallback symbol name for an external object doc entry.
func objectDocFallbackName(obj types.Object) string {
	if obj == nil {
		return ""
	}
	return strings.TrimSpace(obj.Name())
}

// addExternalRelation records an external relation for a block and import path.
func addExternalRelation(relations map[string]map[string]map[core.DependencyRelation]struct{}, fromID, importPath string, relation core.DependencyRelation) {
	if fromID == "" || importPath == "" || relation == "" {
		return
	}
	if relations[fromID] == nil {
		relations[fromID] = make(map[string]map[core.DependencyRelation]struct{})
	}
	if relations[fromID][importPath] == nil {
		relations[fromID][importPath] = make(map[core.DependencyRelation]struct{})
	}
	relations[fromID][importPath][relation] = struct{}{}
}

// addPackageDependency adds a package import dependency edge.
func addPackageDependency(edges map[string]core.PackageDependencyEdge, fromID, toID, moduleVersion string) {
	if fromID == "" || toID == "" {
		return
	}
	key := fromID + "->" + toID
	if _, ok := edges[key]; ok {
		return
	}
	edges[key] = core.PackageDependencyEdge{
		FromID:        fromID,
		ToID:          toID,
		ModuleVersion: moduleVersion,
	}
}
