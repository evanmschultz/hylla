// Package structural orchestrates structural ingest for code.
package structural

import (
	"context"
	"fmt"
	"go/ast"
	"go/token"
	"go/types"
	"net/url"
	"os"
	"path/filepath"
	"sort"
	"strings"

	golang "github.com/evanmschultz/hylla/internal/lang/go"
	"golang.org/x/tools/go/packages"
)

// typeIndex holds type-checked metadata for Go packages used to resolve references and definitions.
type typeIndex struct {
	// fset tracks token positions for the loaded packages.
	fset *token.FileSet
	// refs maps declaration positions to their references.
	refs referenceIndex
	// defsByObj maps type objects to their declaration positions.
	defsByObj map[types.Object]declKey
	// objsByPos maps identifier positions to their resolved objects.
	objsByPos map[declKey]types.Object
	// pkgInfoByURI maps file URIs to package metadata.
	pkgInfoByURI map[string]golang.PackageInfo
	// pkgInfoByImport maps import paths to package metadata.
	pkgInfoByImport map[string]golang.PackageInfo
	// usesByURI stores identifier/object uses keyed by file URI for declaration-local semantic scans.
	usesByURI map[string][]objectUse
	// activePaths stores the active compiled files for the selected build context.
	activePaths map[string]struct{}
}

// objectUse captures one resolved identifier use with its source position.
type objectUse struct {
	// Position pinpoints the identifier use inside one file.
	Position golang.Position
	// Object is the resolved type-checked object for the identifier.
	Object types.Object
}

// buildTarget captures optional build-context overrides for package loading.
type buildTarget struct {
	// GOOS overrides the target operating system.
	GOOS string
	// GOARCH overrides the target architecture.
	GOARCH string
	// Tags applies additional build tags for package loading.
	Tags []string
	// DisableWorkspace disables ancestor go.work discovery for nested-module loads.
	DisableWorkspace bool
}

// Enabled reports whether any build-context override was provided.
func (t buildTarget) Enabled() bool {
	return strings.TrimSpace(t.GOOS) != "" ||
		strings.TrimSpace(t.GOARCH) != "" ||
		len(normalizeBuildTags(t.Tags)) > 0 ||
		t.DisableWorkspace
}

// buildTypeIndex loads packages for the module roots and precomputes references/definitions.
func buildTypeIndex(ctx context.Context, roots []string, target buildTarget) (*typeIndex, error) {
	if len(roots) == 0 {
		return nil, fmt.Errorf("module roots are empty")
	}
	fset := token.NewFileSet()
	pkgs, err := loadPackages(ctx, fset, roots, target)
	if err != nil {
		return nil, err
	}
	index := &typeIndex{
		fset:            fset,
		refs:            make(referenceIndex),
		defsByObj:       make(map[types.Object]declKey),
		objsByPos:       make(map[declKey]types.Object),
		pkgInfoByURI:    make(map[string]golang.PackageInfo),
		pkgInfoByImport: make(map[string]golang.PackageInfo),
		usesByURI:       make(map[string][]objectUse),
		activePaths:     make(map[string]struct{}),
	}
	index.indexPackages(pkgs)
	return index, nil
}

// PackageInfo returns cached package metadata for a file URI.
func (t *typeIndex) PackageInfo(uri string) (golang.PackageInfo, bool) {
	if t == nil {
		return golang.PackageInfo{}, false
	}
	info, ok := t.pkgInfoByURI[uri]
	return info, ok
}

// References returns precomputed references for a declaration key.
func (t *typeIndex) References(key declKey) ([]golang.Reference, bool) {
	if t == nil {
		return nil, false
	}
	refs, ok := t.refs[key]
	return refs, ok
}

// ObjectUses returns type-checked identifier uses for one file URI.
func (t *typeIndex) ObjectUses(uri string) []objectUse {
	if t == nil {
		return nil
	}
	uses := t.usesByURI[uri]
	if len(uses) == 0 {
		return nil
	}
	cloned := make([]objectUse, len(uses))
	copy(cloned, uses)
	return cloned
}

// IsActivePath reports whether a file path is active for the selected build context.
func (t *typeIndex) IsActivePath(path string) bool {
	if t == nil {
		return false
	}
	if len(t.activePaths) == 0 {
		return true
	}
	_, ok := t.activePaths[normalizeFilePath(path)]
	return ok
}

// ResolveDefinition resolves a definition at a position using type info.
func (t *typeIndex) ResolveDefinition(ctx context.Context, uri string, pos golang.Position) (golang.Definition, golang.PackageInfo, bool, error) {
	_ = ctx
	if t == nil {
		return golang.Definition{}, golang.PackageInfo{}, false, nil
	}
	key := declKey{URI: uri, Line: pos.Line, Column: pos.Column}
	obj, ok := t.objsByPos[key]
	if !ok || obj == nil {
		return golang.Definition{}, golang.PackageInfo{}, false, nil
	}
	def, defURI, defPos := definitionFromObject(t.fset, obj)
	if def.URI == "" {
		def.URI = defURI
	}
	if def.URI == "" {
		def.URI = uri
	}
	if def.Position == (golang.Position{}) {
		def.Position = defPos
	}
	pkgInfo := t.packageInfoForObject(obj, def.URI)
	def.PackageImportPath = pkgInfo.ImportPath
	return def, pkgInfo, true, nil
}

// indexPackages scans loaded packages and fills reference/definition maps.
func (t *typeIndex) indexPackages(pkgs []*packages.Package) {
	if t == nil {
		return
	}
	for _, pkg := range pkgs {
		if pkg == nil {
			continue
		}
		info := packageInfoFromPackage(pkg)
		for _, path := range packageFilePaths(pkg) {
			normalizedPath := normalizeFilePath(path)
			t.activePaths[normalizedPath] = struct{}{}
			uri := fileURIFromPath(normalizedPath)
			if _, ok := t.pkgInfoByURI[uri]; !ok {
				t.pkgInfoByURI[uri] = info
			}
		}
		t.registerPackageInfo(pkg, info)
		t.indexDefs(pkg)
		t.indexUses(pkg)
	}
}

// registerPackageInfo stores canonical package metadata under every relevant import-path key.
func (t *typeIndex) registerPackageInfo(pkg *packages.Package, info golang.PackageInfo) {
	if t == nil || strings.TrimSpace(info.ImportPath) == "" {
		return
	}
	if t.pkgInfoByImport[info.ImportPath].ImportPath == "" {
		t.pkgInfoByImport[info.ImportPath] = info
	}
	if pkg == nil {
		return
	}
	rawImportPath := strings.TrimSpace(pkg.PkgPath)
	if rawImportPath == "" || rawImportPath == info.ImportPath {
		return
	}
	if rawImportPath == "command-line-arguments" {
		return
	}
	if t.pkgInfoByImport[rawImportPath].ImportPath == "" {
		t.pkgInfoByImport[rawImportPath] = info
	}
}

// indexDefs maps package-scope definitions to declaration keys.
func (t *typeIndex) indexDefs(pkg *packages.Package) {
	if t == nil || pkg == nil || pkg.TypesInfo == nil || pkg.Types == nil {
		return
	}
	for ident, obj := range pkg.TypesInfo.Defs {
		if obj == nil || ident == nil {
			continue
		}
		if !isPackageScope(obj, pkg.Types) {
			continue
		}
		key, ok := declKeyFromIdent(t.fset, ident)
		if !ok {
			continue
		}
		t.defsByObj[obj] = key
		t.refs[key] = nil
		t.objsByPos[key] = obj
	}
}

// indexUses records references from identifier usages.
func (t *typeIndex) indexUses(pkg *packages.Package) {
	if t == nil || pkg == nil || pkg.TypesInfo == nil {
		return
	}
	for ident, obj := range pkg.TypesInfo.Uses {
		if obj == nil || ident == nil {
			continue
		}
		if key, ok := t.defsByObj[obj]; ok {
			ref, ok := referenceFromIdent(t.fset, ident)
			if !ok {
				continue
			}
			t.refs[key] = append(t.refs[key], ref)
		}
		t.recordObjectPosition(ident, obj)
		t.recordObjectUse(ident, obj)
	}
}

// recordObjectPosition caches object lookups by identifier position.
func (t *typeIndex) recordObjectPosition(ident *ast.Ident, obj types.Object) {
	if t == nil || ident == nil || obj == nil {
		return
	}
	key, ok := declKeyFromIdent(t.fset, ident)
	if !ok {
		return
	}
	if _, exists := t.objsByPos[key]; !exists {
		t.objsByPos[key] = obj
	}
}

// recordObjectUse appends one identifier/object use to the per-file use index.
func (t *typeIndex) recordObjectUse(ident *ast.Ident, obj types.Object) {
	if t == nil || ident == nil || obj == nil {
		return
	}
	key, ok := declKeyFromIdent(t.fset, ident)
	if !ok || key.URI == "" {
		return
	}
	t.usesByURI[key.URI] = append(t.usesByURI[key.URI], objectUse{
		Position: golang.Position{Line: key.Line, Column: key.Column},
		Object:   obj,
	})
}

// packageInfoForObject resolves package metadata for a resolved object.
func (t *typeIndex) packageInfoForObject(obj types.Object, uri string) golang.PackageInfo {
	if t == nil || obj == nil {
		return golang.PackageInfo{}
	}
	if info, ok := t.pkgInfoByURI[uri]; ok {
		return info
	}
	if obj.Pkg() != nil {
		if info, ok := t.pkgInfoByImport[obj.Pkg().Path()]; ok {
			return info
		}
		return golang.PackageInfo{
			ImportPath: obj.Pkg().Path(),
			Name:       obj.Pkg().Name(),
		}
	}
	return golang.PackageInfo{}
}

// loadPackages loads packages for each module root using go/packages.
func loadPackages(ctx context.Context, fset *token.FileSet, roots []string, target buildTarget) ([]*packages.Package, error) {
	if len(roots) == 0 {
		return nil, fmt.Errorf("module roots are empty")
	}
	uniqueRoots := append([]string(nil), roots...)
	sort.Strings(uniqueRoots)
	normalizedTarget := normalizeBuildTarget(target)
	cfg := &packages.Config{
		Context: ctx,
		Mode:    packages.NeedName | packages.NeedModule | packages.NeedFiles | packages.NeedCompiledGoFiles | packages.NeedSyntax | packages.NeedTypes | packages.NeedTypesInfo | packages.NeedImports | packages.NeedDeps | packages.NeedForTest,
		Fset:    fset,
		Tests:   true,
	}
	if normalizedTarget.Enabled() {
		cfg.Env = packagesEnv(normalizedTarget)
		cfg.BuildFlags = packagesBuildFlags(normalizedTarget)
	}
	var all []*packages.Package
	for _, root := range uniqueRoots {
		if strings.TrimSpace(root) == "" {
			continue
		}
		cfg.Dir = root
		pkgs, err := packages.Load(cfg, "./...")
		if err != nil {
			return nil, fmt.Errorf("load packages: %w", err)
		}
		for _, pkg := range pkgs {
			if strings.TrimSpace(pkg.ForTest) != "" {
				continue
			}
			if err := packageLoadError(pkg); err != nil {
				if isReferenceBuildConstraintError(err) {
					continue
				}
				return nil, err
			}
		}
		all = append(all, pkgs...)
	}
	return all, nil
}

// normalizeBuildTarget trims and canonicalizes build-target inputs.
func normalizeBuildTarget(target buildTarget) buildTarget {
	return buildTarget{
		GOOS:             strings.TrimSpace(target.GOOS),
		GOARCH:           strings.TrimSpace(target.GOARCH),
		Tags:             normalizeBuildTags(target.Tags),
		DisableWorkspace: target.DisableWorkspace,
	}
}

// normalizeBuildTags trims, deduplicates, and sorts build tags.
func normalizeBuildTags(tags []string) []string {
	if len(tags) == 0 {
		return nil
	}
	seen := make(map[string]struct{}, len(tags))
	normalized := make([]string, 0, len(tags))
	for _, tag := range tags {
		tag = strings.TrimSpace(tag)
		if tag == "" {
			continue
		}
		if _, ok := seen[tag]; ok {
			continue
		}
		seen[tag] = struct{}{}
		normalized = append(normalized, tag)
	}
	sort.Strings(normalized)
	return normalized
}

// packagesEnv builds the process environment for go/packages with target overrides.
func packagesEnv(target buildTarget) []string {
	env := append([]string(nil), os.Environ()...)
	overrides := map[string]string{}
	if target.GOOS != "" {
		overrides["GOOS"] = target.GOOS
	}
	if target.GOARCH != "" {
		overrides["GOARCH"] = target.GOARCH
	}
	if target.DisableWorkspace {
		overrides["GOWORK"] = "off"
	}
	return mergePackagesEnv(env, overrides)
}

// mergePackagesEnv replaces existing environment variables with overrides.
func mergePackagesEnv(base []string, overrides map[string]string) []string {
	if len(overrides) == 0 {
		return base
	}
	out := make([]string, 0, len(base)+len(overrides))
	used := make(map[string]struct{}, len(overrides))
	for _, entry := range base {
		key := entry
		if idx := strings.Index(entry, "="); idx >= 0 {
			key = entry[:idx]
		}
		if value, ok := overrides[key]; ok {
			out = append(out, key+"="+value)
			used[key] = struct{}{}
			continue
		}
		out = append(out, entry)
	}
	for key, value := range overrides {
		if _, ok := used[key]; ok {
			continue
		}
		out = append(out, key+"="+value)
	}
	return out
}

// packagesBuildFlags builds go/packages build flags for optional build tags.
func packagesBuildFlags(target buildTarget) []string {
	if len(target.Tags) == 0 {
		return nil
	}
	return []string{"-tags=" + strings.Join(target.Tags, ",")}
}

// normalizeFilePath canonicalizes a file path for stable map keys.
func normalizeFilePath(path string) string {
	path = strings.TrimSpace(path)
	if path == "" {
		return ""
	}
	abs, err := filepath.Abs(path)
	if err != nil {
		return filepath.Clean(path)
	}
	return filepath.Clean(abs)
}

// packageInfoFromPackage builds package metadata from a loaded package.
func packageInfoFromPackage(pkg *packages.Package) golang.PackageInfo {
	if pkg == nil {
		return golang.PackageInfo{}
	}
	info := golang.PackageInfo{
		ImportPath: pkg.PkgPath,
		Name:       pkg.Name,
	}
	if pkg.Module != nil {
		info.ModulePath = pkg.Module.Path
		info.ModuleVersion = pkg.Module.Version
		info.GoVersion = pkg.Module.GoVersion
	}
	return golang.CanonicalizeLoadedPackageInfo(info, packageFilePaths(pkg))
}

// packageFilePaths returns the compiled Go files for the package.
func packageFilePaths(pkg *packages.Package) []string {
	if pkg == nil {
		return nil
	}
	files := append([]string(nil), pkg.CompiledGoFiles...)
	if len(files) == 0 {
		files = append(files, pkg.GoFiles...)
	}
	return files
}

// packageLoadError joins package load errors into a single failure.
func packageLoadError(pkg *packages.Package) error {
	if pkg == nil {
		return fmt.Errorf("package is nil")
	}
	if len(pkg.Errors) == 0 {
		return nil
	}
	parts := make([]string, 0, len(pkg.Errors))
	for _, pkgErr := range pkg.Errors {
		parts = append(parts, pkgErr.Error())
	}
	if len(parts) == 0 {
		return nil
	}
	return fmt.Errorf("package load errors: %s", strings.Join(parts, "; "))
}

// declKeyFromIdent converts an identifier position into a declaration key.
func declKeyFromIdent(fset *token.FileSet, ident *ast.Ident) (declKey, bool) {
	if fset == nil || ident == nil {
		return declKey{}, false
	}
	pos := fset.Position(ident.Pos())
	if pos.Filename == "" {
		return declKey{}, false
	}
	uri := fileURIFromPath(pos.Filename)
	return declKey{
		URI:    uri,
		Line:   pos.Line - 1,
		Column: pos.Column - 1,
	}, true
}

// referenceFromIdent converts an identifier into a reference range.
func referenceFromIdent(fset *token.FileSet, ident *ast.Ident) (golang.Reference, bool) {
	if fset == nil || ident == nil {
		return golang.Reference{}, false
	}
	start := fset.Position(ident.Pos())
	end := fset.Position(ident.End())
	if start.Filename == "" {
		return golang.Reference{}, false
	}
	uri := fileURIFromPath(start.Filename)
	ref := golang.Reference{
		URI: uri,
		Range: golang.Range{
			Start: golang.Position{Line: start.Line - 1, Column: start.Column - 1},
			End:   golang.Position{Line: end.Line - 1, Column: end.Column - 1},
		},
	}
	return ref, true
}

// definitionFromObject builds a definition from a types.Object.
func definitionFromObject(fset *token.FileSet, obj types.Object) (golang.Definition, string, golang.Position) {
	if fset == nil || obj == nil {
		return golang.Definition{}, "", golang.Position{}
	}
	pos := fset.Position(obj.Pos())
	if !pos.IsValid() {
		return golang.Definition{Name: obj.Name(), Receiver: receiverName(obj)}, "", golang.Position{}
	}
	uri := ""
	if pos.Filename != "" {
		uri = fileURIFromPath(pos.Filename)
	}
	def := golang.Definition{
		Name:     obj.Name(),
		Receiver: receiverName(obj),
		URI:      uri,
		Position: golang.Position{Line: pos.Line - 1, Column: pos.Column - 1},
	}
	return def, uri, def.Position
}

// receiverName extracts a receiver type name for method objects.
func receiverName(obj types.Object) string {
	fn, ok := obj.(*types.Func)
	if !ok {
		return ""
	}
	sig, ok := fn.Type().(*types.Signature)
	if !ok || sig.Recv() == nil {
		return ""
	}
	return namedTypeName(sig.Recv().Type())
}

// namedTypeName reduces a receiver type to its named identifier.
func namedTypeName(typ types.Type) string {
	switch value := typ.(type) {
	case *types.Pointer:
		return namedTypeName(value.Elem())
	case *types.Named:
		return value.Obj().Name()
	default:
		return ""
	}
}

// isPackageScope reports whether an object belongs to the package scope.
func isPackageScope(obj types.Object, pkg *types.Package) bool {
	if obj == nil || pkg == nil {
		return false
	}
	return obj.Parent() == pkg.Scope()
}

// fileURIFromPath converts a filesystem path into a file:// URI.
func fileURIFromPath(path string) string {
	abs, err := filepath.Abs(path)
	if err == nil {
		path = abs
	}
	uri := url.URL{Scheme: "file", Path: filepath.ToSlash(path)}
	return uri.String()
}
