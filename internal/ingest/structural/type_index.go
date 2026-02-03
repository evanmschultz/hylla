// Package structural orchestrates structural ingest for code.
package structural

import (
	"context"
	"fmt"
	"go/ast"
	"go/token"
	"go/types"
	"net/url"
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
}

// buildTypeIndex loads packages for the module roots and precomputes references/definitions.
func buildTypeIndex(ctx context.Context, roots []string) (*typeIndex, error) {
	if len(roots) == 0 {
		return nil, fmt.Errorf("module roots are empty")
	}
	fset := token.NewFileSet()
	pkgs, err := loadPackages(ctx, fset, roots)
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
			uri := fileURIFromPath(path)
			if _, ok := t.pkgInfoByURI[uri]; !ok {
				t.pkgInfoByURI[uri] = info
			}
		}
		if info.ImportPath != "" && t.pkgInfoByImport[info.ImportPath].ImportPath == "" {
			t.pkgInfoByImport[info.ImportPath] = info
		}
		t.indexDefs(pkg)
		t.indexUses(pkg)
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

// packageInfoForObject resolves package metadata for a resolved object.
func (t *typeIndex) packageInfoForObject(obj types.Object, uri string) golang.PackageInfo {
	if t == nil || obj == nil {
		return golang.PackageInfo{}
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
	if info, ok := t.pkgInfoByURI[uri]; ok {
		return info
	}
	return golang.PackageInfo{}
}

// loadPackages loads packages for each module root using go/packages.
func loadPackages(ctx context.Context, fset *token.FileSet, roots []string) ([]*packages.Package, error) {
	if len(roots) == 0 {
		return nil, fmt.Errorf("module roots are empty")
	}
	uniqueRoots := append([]string(nil), roots...)
	sort.Strings(uniqueRoots)
	cfg := &packages.Config{
		Context: ctx,
		Mode:    packages.NeedName | packages.NeedModule | packages.NeedFiles | packages.NeedCompiledGoFiles | packages.NeedSyntax | packages.NeedTypes | packages.NeedTypesInfo | packages.NeedImports | packages.NeedDeps | packages.NeedForTest,
		Fset:    fset,
		Tests:   true,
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
	return info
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
