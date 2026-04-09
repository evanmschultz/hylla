// Package structural orchestrates structural ingest for code.
package structural

import (
	"context"
	"go/token"
	"go/types"
	"os"
	"path/filepath"
	"strings"
	"testing"

	golang "github.com/evanmschultz/hylla/internal/lang/go"
	"golang.org/x/tools/go/packages"
)

// TestLoadPackages_TargetGOOS_SelectsMatchingFiles verifies GOOS overrides pick the expected variant files.
func TestLoadPackages_TargetGOOS_SelectsMatchingFiles(t *testing.T) {
	ctx := context.Background()
	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/variant\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoDir, "variant_other.go"), []byte(`//go:build !windows
package variant

func enableVirtualTerminalProcessing() {}
`), 0o600); err != nil {
		t.Fatalf("write variant_other.go: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoDir, "variant_windows.go"), []byte(`//go:build windows
package variant

func enableVirtualTerminalProcessing() {}
`), 0o600); err != nil {
		t.Fatalf("write variant_windows.go: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoDir, "common.go"), []byte(`package variant

func Common() {}
`), 0o600); err != nil {
		t.Fatalf("write common.go: %v", err)
	}

	windowsPkgs, err := loadPackages(ctx, token.NewFileSet(), []string{repoDir}, buildTarget{GOOS: "windows", GOARCH: "amd64"})
	if err != nil {
		t.Fatalf("load windows packages: %v", err)
	}
	windowsFiles := packageFilesForImportPath(windowsPkgs, "example.com/variant")
	assertContainsBaseName(t, windowsFiles, "variant_windows.go")
	assertOmitsBaseName(t, windowsFiles, "variant_other.go")

	linuxPkgs, err := loadPackages(ctx, token.NewFileSet(), []string{repoDir}, buildTarget{GOOS: "linux", GOARCH: "amd64"})
	if err != nil {
		t.Fatalf("load linux packages: %v", err)
	}
	linuxFiles := packageFilesForImportPath(linuxPkgs, "example.com/variant")
	assertContainsBaseName(t, linuxFiles, "variant_other.go")
	assertOmitsBaseName(t, linuxFiles, "variant_windows.go")
}

// TestLoadPackages_DisableWorkspaceIgnoresExcludedAncestorGoWork verifies nested-module loads can opt out of an excluding parent workspace.
func TestLoadPackages_DisableWorkspaceIgnoresExcludedAncestorGoWork(t *testing.T) {
	ctx := context.Background()
	repoDir := t.TempDir()
	moduleDir := filepath.Join(repoDir, "nested")
	otherDir := filepath.Join(repoDir, "other")
	if err := os.MkdirAll(moduleDir, 0o700); err != nil {
		t.Fatalf("mkdir module dir: %v", err)
	}
	if err := os.MkdirAll(otherDir, 0o700); err != nil {
		t.Fatalf("mkdir other dir: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoDir, "go.work"), []byte("go 1.24.0\n\nuse ./other\n"), 0o600); err != nil {
		t.Fatalf("write go.work: %v", err)
	}
	if err := os.WriteFile(filepath.Join(moduleDir, "go.mod"), []byte("module example.com/nested\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write nested go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(moduleDir, "nested.go"), []byte("package nested\n\nfunc Value() int { return 1 }\n"), 0o600); err != nil {
		t.Fatalf("write nested.go: %v", err)
	}
	if err := os.WriteFile(filepath.Join(otherDir, "go.mod"), []byte("module example.com/other\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write other go.mod: %v", err)
	}

	if _, err := loadPackages(ctx, token.NewFileSet(), []string{moduleDir}, buildTarget{}); err == nil {
		t.Fatalf("expected parent go.work to block nested module load")
	}
	pkgs, err := loadPackages(ctx, token.NewFileSet(), []string{moduleDir}, buildTarget{DisableWorkspace: true})
	if err != nil {
		t.Fatalf("load packages with workspace disabled: %v", err)
	}
	files := packageFilesForImportPath(pkgs, "example.com/nested")
	assertContainsBaseName(t, files, "nested.go")
}

// TestPackagesEnv_DisableWorkspaceOverridesExistingValue verifies GOWORK=off replaces inherited workspace settings.
func TestPackagesEnv_DisableWorkspaceOverridesExistingValue(t *testing.T) {
	t.Setenv("GOWORK", "/tmp/parent/go.work")
	env := packagesEnv(buildTarget{DisableWorkspace: true})
	envMap := make(map[string]string, len(env))
	for _, entry := range env {
		parts := strings.SplitN(entry, "=", 2)
		if len(parts) != 2 {
			continue
		}
		envMap[parts[0]] = parts[1]
	}
	if envMap["GOWORK"] != "off" {
		t.Fatalf("GOWORK = %q, want off", envMap["GOWORK"])
	}
}

// TestPackageInfoFromPackage_CanonicalizesRootMain verifies type-index package metadata uses
// canonical in-repo package identity instead of the synthetic loader package path.
func TestPackageInfoFromPackage_CanonicalizesRootMain(t *testing.T) {
	t.Parallel()

	dir := t.TempDir()
	filePath := filepath.Join(dir, "magefile.go")
	if err := os.WriteFile(filepath.Join(dir, "go.mod"), []byte("module example.com/test\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filePath, []byte("//go:build mage\n\npackage main\n"), 0o600); err != nil {
		t.Fatalf("write magefile.go: %v", err)
	}

	info := packageInfoFromPackage(&packages.Package{
		Name:            "main",
		PkgPath:         "command-line-arguments",
		GoFiles:         []string{filePath},
		CompiledGoFiles: []string{filePath},
		Module: &packages.Module{
			Path:      "example.com/test",
			GoVersion: "1.26.0",
		},
	})

	want := golang.PackageInfo{
		ImportPath: "example.com/test",
		Name:       "main",
		ModulePath: "example.com/test",
		GoVersion:  "1.26.0",
	}
	if info != want {
		t.Fatalf("packageInfoFromPackage() = %#v, want %#v", info, want)
	}
}

// TestPackageInfoForObject_PrefersDefinitionURI verifies object-level lookups resolve canonical package
// metadata from the definition file URI instead of the synthetic loader package path.
func TestPackageInfoForObject_PrefersDefinitionURI(t *testing.T) {
	t.Parallel()

	index := &typeIndex{
		pkgInfoByImport: make(map[string]golang.PackageInfo),
		pkgInfoByURI:    make(map[string]golang.PackageInfo),
	}
	info := golang.PackageInfo{
		ImportPath: "example.com/test",
		Name:       "main",
		ModulePath: "example.com/test",
		GoVersion:  "1.26.0",
	}
	const uri = "file:///tmp/example.com/test/magefile.go"
	index.pkgInfoByURI[uri] = info

	objPkg := types.NewPackage("command-line-arguments", "main")
	obj := types.NewTypeName(token.NoPos, objPkg, "Thing", nil)
	got := index.packageInfoForObject(obj, uri)
	if got != info {
		t.Fatalf("packageInfoForObject() = %#v, want %#v", got, info)
	}
}

// packageFilesForImportPath returns compiled Go files for the requested import path.
func packageFilesForImportPath(pkgs []*packages.Package, importPath string) []string {
	for _, pkg := range pkgs {
		if pkg == nil || strings.TrimSpace(pkg.ForTest) != "" {
			continue
		}
		if pkg.PkgPath == importPath {
			return packageFilePaths(pkg)
		}
	}
	return nil
}

// assertContainsBaseName verifies at least one file has the requested base name.
func assertContainsBaseName(t *testing.T, files []string, base string) {
	t.Helper()
	for _, file := range files {
		if filepath.Base(file) == base {
			return
		}
	}
	t.Fatalf("expected %q in %v", base, files)
}

// assertOmitsBaseName verifies no file has the requested base name.
func assertOmitsBaseName(t *testing.T, files []string, base string) {
	t.Helper()
	for _, file := range files {
		if filepath.Base(file) == base {
			t.Fatalf("did not expect %q in %v", base, files)
		}
	}
}
