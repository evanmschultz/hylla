// Package structural orchestrates structural ingest for code.
package structural

import (
	"context"
	"go/token"
	"os"
	"path/filepath"
	"strings"
	"testing"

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
