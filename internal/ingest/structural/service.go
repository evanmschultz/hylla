// Package structural orchestrates structural ingest for code.
package structural

import (
	"context"
	"fmt"
	"os"
	"sort"
	"strings"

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
}

// Request describes a structural ingest run for a set of files.
type Request struct {
	RepoRef   core.RepoRef
	RunID     string
	Version   core.VersionInterval
	FilePaths []string
}

// NewService builds a structural ingest service with required ports.
func NewService(parser ports.ParserPort, lsp ports.LSPPort, storage ports.StoragePort) (*Service, error) {
	if parser == nil {
		return nil, fmt.Errorf("parser port is nil")
	}
	if lsp == nil {
		return nil, fmt.Errorf("lsp port is nil")
	}
	if storage == nil {
		return nil, fmt.Errorf("storage port is nil")
	}
	return &Service{parser: parser, lsp: lsp, storage: storage}, nil
}

// Ingest parses files, builds structural nodes, and writes them to storage.
func (s *Service) Ingest(ctx context.Context, req Request) error {
	batch, err := s.BuildBatch(ctx, req)
	if err != nil {
		return err
	}
	if err := s.storage.WriteStructural(ctx, batch); err != nil {
		if req.RunID != "" {
			if cleanupErr := s.storage.DeleteRun(ctx, req.RepoRef, req.RunID); cleanupErr != nil {
				return fmt.Errorf("write structural: %w; cleanup run: %v", err, cleanupErr)
			}
		}
		return fmt.Errorf("write structural: %w", err)
	}
	return nil
}

// DeleteFiles removes structural data for removed files.
func (s *Service) DeleteFiles(ctx context.Context, repoRef core.RepoRef, paths []string) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	if len(paths) == 0 {
		return nil
	}
	if err := s.storage.DeleteFilePaths(ctx, repoRef, paths); err != nil {
		return fmt.Errorf("delete file paths: %w", err)
	}
	return nil
}

// BuildBatch builds a structural batch without persisting it.
func (s *Service) BuildBatch(ctx context.Context, req Request) (core.StructuralBatch, error) {
	if s == nil {
		return core.StructuralBatch{}, fmt.Errorf("service is nil")
	}
	if len(req.FilePaths) == 0 {
		return core.StructuralBatch{}, nil
	}

	files, refIndex, err := s.expandFileSet(ctx, req.FilePaths)
	if err != nil {
		return core.StructuralBatch{}, err
	}

	resolver, err := resolve.NewResolver(s.lsp, s.parser)
	if err != nil {
		return core.StructuralBatch{}, fmt.Errorf("resolver: %w", err)
	}

	pkgByURI := make(map[string]golang.PackageInfo, len(files))
	projects := make(map[string]core.Project)
	packages := make(map[string]core.Package)
	packageImports := make(map[string]map[string]struct{})

	for _, file := range files {
		pkgInfo, err := s.lsp.PackageInfo(ctx, file.URI)
		if err != nil {
			return core.StructuralBatch{}, fmt.Errorf("package info: %w", err)
		}
		pkgByURI[file.URI] = pkgInfo

		projectID := projectIDForPackage(req.RepoRef, pkgInfo)
		if _, ok := projects[projectID]; !ok {
			projects[projectID] = core.Project{
				ID:        projectID,
				RepoRef:   req.RepoRef,
				Version:   req.Version,
				RunID:     req.RunID,
				GoVersion: pkgInfo.GoVersion,
			}
		}

		testPkg := golang.IsTestPackage(file.PackageName) || golang.IsTestFile(file.Path)
		if existing, ok := packages[pkgInfo.ImportPath]; ok {
			existing.IsTest = existing.IsTest || testPkg
			existing.Build = mergeBuildLabels(existing.Build, file.Build)
			packages[pkgInfo.ImportPath] = existing
		} else {
			packages[pkgInfo.ImportPath] = core.Package{
				ID:         pkgInfo.ImportPath,
				ParentID:   projectID,
				RepoRef:    req.RepoRef,
				Version:    req.Version,
				RunID:      req.RunID,
				Build:      file.Build,
				Internal:   golang.IsInternalImport(pkgInfo.ImportPath),
				IsTest:     testPkg,
				ModulePath: pkgInfo.ModulePath,
			}
		}
	}

	cache := newFileCache(s.parser, s.lsp, files, pkgByURI)

	typeIndex := make(map[string]map[string]string)
	for _, file := range files {
		pkgInfo := pkgByURI[file.URI]
		for _, decl := range file.Decls {
			if !isTypeDeclKind(decl.Kind) {
				continue
			}
			id := golang.BuildID(pkgInfo.ImportPath, golang.Definition{Name: decl.Name})
			if typeIndex[pkgInfo.ImportPath] == nil {
				typeIndex[pkgInfo.ImportPath] = make(map[string]string)
			}
			typeIndex[pkgInfo.ImportPath][decl.Name] = id
		}
	}

	blocks := make(map[string]core.Block)
	blockPackages := make(map[string]string)
	containsEdges := make(map[string]core.ContainsEdge)
	dependencyEdges := make(map[string]core.DependencyEdge)
	packageDependencies := make(map[string]core.PackageDependencyEdge)
	declTargets := make([]declTarget, 0)
	for _, pkg := range packages {
		addContains(containsEdges, pkg.ParentID, pkg.ID)
	}
	for _, file := range files {
		pkgInfo := pkgByURI[file.URI]
		pkg := packages[pkgInfo.ImportPath]
		for _, imp := range file.Imports {
			if packageImports[pkg.ID] == nil {
				packageImports[pkg.ID] = make(map[string]struct{})
			}
			if imp.Path != "" {
				packageImports[pkg.ID][imp.Path] = struct{}{}
			}
			if _, ok := packages[imp.Path]; ok {
				addPackageDependency(packageDependencies, pkg.ID, imp.Path, "")
			}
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
				receiverID, err = resolveReceiverTypeID(ctx, resolver, file.URI, decl, pkgInfo, typeIndex[pkgInfo.ImportPath])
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
				RepoRef:        req.RepoRef,
				Version:        req.Version,
				RunID:          req.RunID,
				Kind:           decl.Kind,
				Visibility:     golang.VisibilityForName(decl.Name),
				FilePath:       file.Path,
				ReceiverTypeID: receiverID,
				Internal:       pkg.Internal,
				Build:          file.Build,
				IsTest:         isTest,
			}
			blocks[id] = block
			blockPackages[id] = pkg.ID

			addContains(containsEdges, pkg.ID, id)
			if decl.Receiver != "" {
				addContains(containsEdges, receiverID, id)
				addDependencyEdge(dependencyEdges, id, receiverID, core.RelationUsesType, decl.ReceiverRange.Start, "")
			}

			declTargets = append(declTargets, declTarget{
				FileURI: file.URI,
				Decl:    decl,
				BlockID: id,
				PkgInfo: pkgInfo,
			})
		}
	}

	for _, target := range declTargets {
		if target.Decl.Name == "" || target.Decl.Name == "_" || isZeroRange(target.Decl.NameRange) {
			continue
		}
		key := declKeyFor(target.FileURI, target.Decl)
		refs, ok := refIndex[key]
		if !ok {
			return core.StructuralBatch{}, fmt.Errorf("reference cache miss for %s", target.Decl.Name)
		}
		for _, ref := range refs {
			if samePosition(ref.URI, ref.Range.Start, target.FileURI, target.Decl.NameRange.Start) {
				continue
			}
			fromDecl, fromPkg, ok, err := cache.DeclAt(ctx, ref.URI, ref.Range.Start)
			if err != nil {
				return core.StructuralBatch{}, err
			}
			if !ok {
				continue
			}
			fromID := golang.BuildID(fromPkg.ImportPath, golang.Definition{Name: fromDecl.Name, Receiver: fromDecl.Receiver})
			if fromID == target.BlockID {
				continue
			}
			relation := golang.DefaultRelationForKind(target.Decl.Kind)
			astFile, err := cache.AST(ctx, ref.URI)
			if err != nil {
				return core.StructuralBatch{}, err
			}
			if rel, ok := golang.RelationForUsage(astFile, ref.Range.Start, target.Decl.Kind); ok {
				relation = rel
			}
			addDependencyEdge(dependencyEdges, fromID, target.BlockID, relation, ref.Range.Start, target.PkgInfo.ModuleVersion)
		}
	}

	assignDependencySlices(blocks, dependencyEdges, blockPackages, packageImports, packages)
	assignSCCAndLevels(blocks, dependencyEdges, req.RepoRef, req.Version.Start)

	batch := core.StructuralBatch{
		Projects:            mapValues(projects),
		Packages:            mapValues(packages),
		Blocks:              mapValues(blocks),
		ContainsEdges:       mapValues(containsEdges),
		BlockDependencies:   mapValues(dependencyEdges),
		PackageDependencies: mapValues(packageDependencies),
	}
	return batch, nil
}

// projectIDForPackage determines the project ID for a package.
func projectIDForPackage(repoRef core.RepoRef, info golang.PackageInfo) string {
	if strings.TrimSpace(info.ModulePath) != "" {
		return info.ModulePath
	}
	if strings.TrimSpace(repoRef.RepoID) != "" {
		return repoRef.RepoID
	}
	return info.ImportPath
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

// resolveReceiverTypeID resolves a method receiver to its fully qualified ID.
func resolveReceiverTypeID(ctx context.Context, resolver *resolve.Resolver, fileURI string, decl golang.Decl, pkgInfo golang.PackageInfo, typeIndex map[string]string) (string, error) {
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

// samePosition reports whether two positions point to the same URI and location.
func samePosition(uri string, pos golang.Position, otherURI string, otherPos golang.Position) bool {
	return uri == otherURI && pos.Line == otherPos.Line && pos.Column == otherPos.Column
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
func addDependencyEdge(edges map[string]core.DependencyEdge, fromID, toID string, relation core.DependencyRelation, pos golang.Position, moduleVersion string) {
	if fromID == "" || toID == "" {
		return
	}
	key := fromID + "->" + toID + ":" + string(relation)
	if _, ok := edges[key]; ok {
		return
	}
	edges[key] = core.DependencyEdge{
		FromID:        fromID,
		ToID:          toID,
		Relation:      relation,
		Line:          pos.Line + 1,
		Column:        pos.Column + 1,
		ModuleVersion: moduleVersion,
	}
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
