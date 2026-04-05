// Package structural orchestrates structural ingest for code.
package structural

import (
	"fmt"
	"go/build"
	"go/doc"
	"go/parser"
	"go/token"
	"os"
	"os/exec"
	"path"
	"runtime"
	"strings"
)

// lookupStdlibGOROOT resolves the GOROOT for one requested toolchain version.
var lookupStdlibGOROOT = toolchainGOROOT

// loadStdlibDocs parses Go stdlib sources for one requested toolchain context and returns docstrings keyed by Hylla IDs.
func loadStdlibDocs(importPath string, goVersion string) (map[string]string, error) {
	importPath = strings.TrimSpace(importPath)
	if importPath == "" {
		return nil, fmt.Errorf("import path is empty")
	}
	ctx, err := stdlibBuildContext(goVersion)
	if err != nil {
		return nil, err
	}
	pkg, err := ctx.Import(importPath, "", build.IgnoreVendor)
	if err != nil {
		return nil, fmt.Errorf("import stdlib package: %w", err)
	}
	allowed := make(map[string]struct{})
	for _, name := range pkg.GoFiles {
		allowed[name] = struct{}{}
	}
	for _, name := range pkg.CgoFiles {
		allowed[name] = struct{}{}
	}
	if len(allowed) == 0 {
		return nil, fmt.Errorf("stdlib package has no go files: %s", importPath)
	}
	fset := token.NewFileSet()
	//nolint:staticcheck // Allowed files are already resolved by go/build for the selected build context.
	pkgs, err := parser.ParseDir(fset, pkg.Dir, stdlibDocFilter(allowed), parser.ParseComments)
	if err != nil {
		return nil, fmt.Errorf("parse stdlib package: %w", err)
	}
	astPkg := pkgs[pkg.Name]
	if astPkg == nil {
		for _, candidate := range pkgs {
			astPkg = candidate
			break
		}
	}
	if astPkg == nil {
		return nil, fmt.Errorf("stdlib package not found: %s", importPath)
	}
	docPkg := doc.New(astPkg, importPath, doc.AllDecls|doc.AllMethods)
	return stdlibDocsFromPackage(importPath, docPkg), nil
}

// stdlibBuildContext resolves the build context for one requested stdlib toolchain version.
func stdlibBuildContext(goVersion string) (build.Context, error) {
	ctx := build.Default
	goVersion = strings.TrimSpace(goVersion)
	if goVersion == "" || sameToolchainLineage(goVersion, runtime.Version()) {
		return ctx, nil
	}
	goroot, err := lookupStdlibGOROOT(goVersion)
	if err != nil {
		return build.Context{}, fmt.Errorf("resolve stdlib goroot for %s: %w", goVersion, err)
	}
	goroot = strings.TrimSpace(goroot)
	if goroot == "" {
		return build.Context{}, fmt.Errorf("stdlib goroot is empty for %s", goVersion)
	}
	ctx.GOROOT = goroot
	return ctx, nil
}

// toolchainGOROOT resolves GOROOT for one requested Go toolchain without downloading a different toolchain.
func toolchainGOROOT(goVersion string) (string, error) {
	toolchain := toolchainName(goVersion)
	if toolchain == "" {
		return "", fmt.Errorf("go version is empty")
	}
	cmd := exec.Command("go", "env", "GOROOT")
	cmd.Env = append(os.Environ(), "GOTOOLCHAIN="+toolchain+"+path")
	output, err := cmd.Output()
	if err != nil {
		return "", fmt.Errorf("go env GOROOT for %s: %w", toolchain, err)
	}
	return strings.TrimSpace(string(output)), nil
}

// toolchainName normalizes one Go version into the toolchain name expected by GOTOOLCHAIN.
func toolchainName(goVersion string) string {
	goVersion = strings.TrimSpace(goVersion)
	if goVersion == "" {
		return ""
	}
	if strings.HasPrefix(goVersion, "go") {
		return goVersion
	}
	return "go" + goVersion
}

// sameToolchainLineage reports whether the requested toolchain version can safely reuse the local stdlib tree.
func sameToolchainLineage(requested string, local string) bool {
	requested = strings.TrimPrefix(strings.TrimSpace(requested), "go")
	local = strings.TrimPrefix(strings.TrimSpace(local), "go")
	if requested == "" || local == "" {
		return false
	}
	if requested == local {
		return true
	}
	if strings.Count(requested, ".") == 1 && strings.HasPrefix(local, requested+".") {
		return true
	}
	return false
}

// stdlibDocFilter filters parsed files to those selected by the Go build.
func stdlibDocFilter(allowed map[string]struct{}) func(os.FileInfo) bool {
	return func(info os.FileInfo) bool {
		if info == nil {
			return false
		}
		if allowed == nil {
			return false
		}
		_, ok := allowed[info.Name()]
		return ok
	}
}

// stdlibDocsFromPackage builds a symbol doc map from a go/doc package.
func stdlibDocsFromPackage(importPath string, pkg *doc.Package) map[string]string {
	docs := make(map[string]string)
	if pkg == nil {
		return docs
	}
	if text := strings.TrimSpace(pkg.Doc); text != "" {
		docs[importPath] = text
	}
	for _, fn := range pkg.Funcs {
		addStdlibDoc(docs, importPath, fn.Name, fn.Doc)
	}
	for _, typ := range pkg.Types {
		addStdlibDoc(docs, importPath, typ.Name, typ.Doc)
		for _, method := range typ.Methods {
			addStdlibDoc(docs, importPath, typ.Name+"."+method.Name, method.Doc)
			addStdlibDoc(docs, importPath, "*"+typ.Name+"."+method.Name, method.Doc)
		}
		for _, fn := range typ.Funcs {
			addStdlibDoc(docs, importPath, fn.Name, fn.Doc)
		}
	}
	for _, value := range pkg.Vars {
		addStdlibValueDocs(docs, importPath, value)
	}
	for _, value := range pkg.Consts {
		addStdlibValueDocs(docs, importPath, value)
	}
	return docs
}

// addStdlibValueDocs adds docs for each name in a const/var group.
func addStdlibValueDocs(docs map[string]string, importPath string, value *doc.Value) {
	if value == nil {
		return
	}
	text := strings.TrimSpace(value.Doc)
	if text == "" {
		return
	}
	for _, name := range value.Names {
		addStdlibDoc(docs, importPath, name, text)
	}
}

// addStdlibDoc records a docstring for a single stdlib symbol.
func addStdlibDoc(docs map[string]string, importPath string, symbol string, text string) {
	if docs == nil {
		return
	}
	symbol = strings.TrimSpace(symbol)
	text = strings.TrimSpace(text)
	if symbol == "" || text == "" {
		return
	}
	docs[path.Join(importPath, symbol)] = text
}
